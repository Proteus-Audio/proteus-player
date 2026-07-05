# CPU Usage Improvement Recommendations

## Current Observations

The app currently has one global `Tick` message every 16 ms in `src/app/mod.rs`. Every tick runs the main idle loop:

- app icon/menu initialization checks
- status refresh for every open window
- pending title tooltip work
- recent-file validation and persistence checks
- macOS open-file handler checks
- native menu polling
- startup dialog checks
- optional debug memory sampling

That means an idle app with a paused long audio file still wakes about 60 times per second and calls `PlaybackController::status()` for every loaded window. That status call asks the underlying `proteus-lib` player for duration, current time, volume, and playing state. Even if each call is individually cheap, this pattern is expensive for a desktop app that should mostly sleep when nothing is playing.

## Highest-Impact Changes

### 1. Replace the global 16 ms tick with state-aware ticking

Use different tick rates depending on what the app is doing:

- actively playing: 100-250 ms is likely enough for timeline updates
- user dragging the timeline or volume slider: 16-33 ms while interaction is active
- paused but recently interacted with: 500-1000 ms for a short grace period
- fully idle with no playing windows: no periodic playback tick, or a very slow 2-5 second maintenance tick

In Iced terms, make `subscription(state)` inspect `ProteusApp` and only include `time::every(...)` when a periodic source is actually needed. The current function ignores state:

```rust
fn subscription(_state: &ProteusApp) -> Subscription<Message> {
    time::every(Duration::from_millis(16)).map(|_| Message::Tick)
}
```

It should become a small scheduler that derives the interval from state, for example `state.tick_interval() -> Option<Duration>`.

### 2. Split `Tick` into playback, maintenance, and integration messages

The current `Message::Tick` performs unrelated work at 60 Hz. Split it into separate messages so each concern can run at the slowest acceptable cadence:

- `PlaybackTick` for timeline/status refresh
- `MaintenanceTick` for recent-file persistence, startup dialog timing, and optional diagnostics
- `NativeMenuTick` only if `muda` cannot provide a better event-driven path
- `MacOpenFilesTick` only if polling is required by the current macOS integration

This preserves the app's message-driven architecture while avoiding unnecessary per-frame work.

### 3. Refresh only windows that need refresh

`ProteusApp::refresh_windows()` currently refreshes every window on every tick. It should skip windows that are not changing:

- skip unloaded windows
- skip paused windows unless a short UI override is active
- skip hibernated windows
- optionally refresh minimized or unfocused paused windows much less often

Each `PlayerWindowState` can expose `needs_playback_refresh(now)` and `preferred_refresh_interval(now)` so the policy stays with window state instead of growing inside `app/mod.rs`.

### 4. Cache static playback metadata

For a loaded file, duration and volume do not need to be read from the player 60 times per second. Cache:

- duration after load and after operations that may change tracks
- volume after load and after volume changes
- playing state immediately after play/pause/reset

While playing, polling `get_time()` may still be needed. While paused, the cached current time is usually enough until the user seeks, resets, shuffles, or resumes.

### 5. Investigate `proteus-lib` idle behavior

The UI loop is a clear issue, but the loaded `proteus-lib::playback::player::Player` may also own audio, decoder, or buffering threads that remain active while paused. Add instrumentation to distinguish:

- CPU with an empty window
- CPU with a loaded but never-played file
- CPU immediately after pause
- CPU after pause for 5, 15, and 60 minutes
- CPU after dropping the player and keeping only file path/current position

If CPU remains high after UI ticks are reduced, add or request a lower-level pause/suspend API in `proteus-lib`.

## Inactive Window Strategy

### Window activity model

Track per-window activity in `PlayerWindowState`:

- `last_user_activity_at`
- `last_playback_activity_at`
- `last_status_refresh_at`
- `lifecycle_state`

Suggested lifecycle:

```rust
enum WindowLifecycle {
    Active,
    Idle,
    Hibernated,
}
```

A window becomes `Idle` when it is paused and has not been focused or interacted with for a short period, such as 1-5 minutes. It becomes `Hibernated` after a longer period, such as 15-30 minutes.

### Hibernate behavior

For a paused inactive loaded window, hibernation should:

- store the path, current time, duration, volume, title, and UI state
- call a new `PlaybackController::hibernate()` method
- stop and drop the underlying `Player`
- keep the window open and render the cached state
- show the same timeline and controls, with no active playback resources

Resuming from hibernation should happen when the user:

- presses play
- seeks
- changes volume
- shuffles or resets
- opens/replaces the file

Resume should recreate the player from the stored path, restore volume, seek to the cached position, and then perform the requested action. This may add a small delay on first interaction, but it should make long-paused windows nearly free.

### Safety notes for hibernation

- Do not hibernate while playing.
- Do not hibernate while the user is dragging a slider.
- Do not hibernate while file loading or dialog work is active.
- Treat resume failure like a normal load failure and surface it through `last_error`.
- Preserve existing multi-window ownership: hibernation state belongs per window, not globally.

## General CPU Improvements

### Move one-time work out of the fast path

`ensure_app_icon()`, `ensure_native_menu()`, and `ensure_macos_open_file_handler()` are guarded, but they are still checked from `Tick`. Prefer running them from startup tasks or a slow maintenance path.

### Make menu handling less poll-heavy

`NativeMenu::poll_action()` is called every 16 ms. If `muda` exposes a receiver that can be bridged into an Iced subscription, prefer an event-driven subscription. If polling is required, poll at a slower cadence when the app is idle.

### Reduce debug sampler impact

The debug memory sampler shells out to `ps` once per second on supported platforms. That is acceptable for a debug feature, but keep it out of normal builds and avoid coupling it to high-frequency UI ticks.

### Avoid unnecessary widget invalidation

When paused, avoid updating state fields to identical values on every tick. If a refresh produces no meaningful change, leave state unchanged so Iced has less work to reconcile and redraw.

### Match UI precision to audio needs

A 16 ms timeline update implies video-like smoothness. For audio playback, 4-10 updates per second is generally enough, and the slider can still be smooth while the user is actively dragging it.

## Suggested Implementation Order

1. Add lightweight CPU instrumentation around `Tick` counts, playback status calls, and per-window refresh counts.
2. Introduce state-aware subscription intervals and reduce active playback ticks to 100-250 ms.
3. Split `Message::Tick` into playback and maintenance messages.
4. Skip playback refresh for paused/inactive windows.
5. Cache duration, volume, and paused status in `PlayerWindowState`.
6. Measure idle CPU again with empty, loaded-paused, and actively playing windows.
7. Add the hibernation lifecycle if loaded-paused CPU is still materially above empty-window CPU.
8. Investigate `proteus-lib` idle threads if hibernation is needed or if CPU remains high after dropping UI tick frequency.

## Success Criteria

- Empty app idle CPU should be near zero.
- Loaded but paused window idle CPU should be near empty-window CPU.
- Multiple paused windows should not multiply wakeups linearly at 60 Hz.
- Active playback should keep timeline updates responsive without requiring 60 Hz polling.
- Hibernated windows should retain enough state to resume playback without surprising the user.
