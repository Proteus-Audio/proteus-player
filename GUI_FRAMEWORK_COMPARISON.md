# Proteus Player GUI framework comparison

Researched on 30 November 2026.

The review uses Player commit `68f6797` and the Author migration proposal at commit `4913c7b`.

## Recommendation

**For the two applications together, prefer egui with eframe and wgpu, provided a small prototype proves the Player's macOS window lifecycle and visual fidelity.** The existing Author migration proposal already recommends that stack for its waveform, mixer, editing, and accessibility requirements. Sharing its shell, controls, testing tools, and integration code would give the Player a concrete reason to migrate. [Author migration proposal](../proteus-author/NATIVE_RUST_MIGRATION.md)

**For the Player considered independently, keeping Iced has the best cost-to-benefit ratio.** Its compact interface and explicit state/effect boundaries already fit the application. Both replacements require rebuilding working UI and platform behavior. This investigation found no measured performance or memory result that justifies that work by itself. [Current application wiring](src/app/mod.rs) · [Playback adapter](src/playback.rs)

**GPUI is the stronger alternative when bespoke desktop presentation and independent window management outweigh framework maintenance risk.** Its explicit pixel dimensions, declarative layout, SVG support, and low-level painting can reproduce this interface. Its current upstream development is closely coupled to Zed and its maintainers warn of frequent breaking changes. Those costs are harder to justify for this small player unless Author independently benefits from GPUI. [GPUI styling API](https://docs.rs/gpui/0.2.2/gpui/trait.Styled.html) · [GPUI SVG](https://docs.rs/gpui/0.2.2/gpui/fn.svg.html) · [GPUI README](https://github.com/zed-industries/zed/blob/main/crates/gpui/README.md)

The recommendation is an engineering judgment based on source and documentation review. Neither replacement was implemented or benchmarked for this report. Exact appearance remains a prototype acceptance condition.

## What the rewrite must preserve

At default zoom the fixed client area is 350 × 110 logical units on macOS and 350 × 136 on Windows and Linux, where it also includes a shortcut footer. The background is `#1f1f1f`, and each of the three control rows is 304 units wide. The timeline uses 12-unit time labels and a 224-unit slider with a 4-unit-thick rail and a 5-unit-radius handle visible on hover and drag. The volume handle is always visible. The center play/pause icon is 30 units, reset and shuffle are 15, and the volume icon is 16. Main spacing is 6 units with 12 units of padding. [Window settings](src/app/effects.rs) · [Styles](src/app/styles.rs) · [Widget composition](src/app/view.rs) · [Reference screenshot](screenshot.webp)

Match the native title bar, including the filename and its macOS tooltip, disabled resizing, and per-window zoom. Preserve the rail and handle cursors, timeline steps of 0.1 percentage points, volume steps of 1 percentage point, and keyboard seeking. [Window settings and title tooltip](src/app/effects.rs) · [Widget composition](src/app/view.rs) · [Slider cursor wrapper](src/app/widgets.rs) · [Shortcut interpretation](src/app/helpers.rs)

Each window owns a playback controller. Windows open, focus, close, and release playback independently. On macOS, closing the final window leaves the application running, allowing later file opens. The application also handles Finder file-open events, startup dialog timing, recent files, native menus, native dialogs, app naming, and icons. These integration requirements dominate the migration risk. [Application lifecycle](src/app/mod.rs) · [Window and application state](src/app/state.rs) · [Platform effects](src/app/effects.rs) · [Native menu](src/native_menu.rs)

The release workflow targets x86-64 and ARM64 on macOS, Windows, and Linux. Packaging currently advertises macOS 11.0 as its minimum and associates several audio formats with `com.proteus.player`. Verify renderer, dependency, and file-association behavior in the installed application, including on the advertised macOS minimum. [Release workflow](.github/workflows/release.yml) · [Packaging configuration](packager.toml)

## Comparison

| Consideration | egui with eframe | GPUI |
| --- | --- | --- |
| Current visual design | Achievable with fixed layout, custom styles, and a small custom slider | Achievable with explicit dimensions, SVG elements, and custom slider painting |
| Best match to existing architecture | Keep semantic messages and effect dispatch around immediate UI functions | Keep domain transitions behind entities, actions, subscriptions, and async completions |
| Independent player windows | Supported, with a significant root-window lifetime constraint | Application opens multiple windows directly, with window lifecycle APIs |
| Shared Author direction | Matches the existing migration proposal | Requires reconsidering that proposal and proving the editor workload |
| Custom audio graphics | Painter and mesh primitives suit waveforms and meters | Canvas and custom elements suit waveforms and meters |
| Accessibility | Documented AccessKit integration and `egui_kittest` | Current upstream has AccessKit integration, requiring revision-specific validation |
| Maintenance | Established standalone eframe integration, still a pre-1.0 API | Explicit frequent-breaking-change warning and Zed coupling |
| Performance gains over this Player | Unproven | Unproven |

The table's suitability assessments are inferences from the implementation and APIs examined below.

## egui gains and losses

### Gains

egui's custom drawing and exact allocation APIs are sufficient for the compact transport. A widget can allocate its interaction rectangle, handle input, and paint the exact rail and handle geometry. The existing SVGs can be loaded through `egui_extras` with its SVG feature, avoiding a replacement icon set. Retaining standard widget interaction where possible reduces the amount of keyboard and focus behavior that must be implemented manually. [Ui allocation APIs](https://docs.rs/egui/latest/egui/struct.Ui.html) · [Painter API](https://docs.rs/egui/latest/egui/struct.Painter.html) · [egui_extras image features](https://docs.rs/egui_extras/0.37.0/egui_extras/)

The largest potential gain is shared engineering with Author. The same Rust components could serve transport controls, time formatting, playback snapshots, accessible sliders, design constants, shortcuts, and integration tests. Author's denser waveform and mixer interface provides more opportunity to benefit from immediate custom drawing than this Player does. eframe supplies the desktop integration and supports wgpu rendering. [Author migration proposal](../proteus-author/NATIVE_RUST_MIGRATION.md) · [eframe documentation](https://docs.rs/eframe/0.37.0/eframe/)

AccessKit and the egui accessibility guide give a documented path for exposing control names, roles, values, and actions. `egui_kittest` supports interaction, accessibility, and screenshot testing. This matters because the Author proposal requires screen-reader operation and Iced's upstream accessibility work remains open. Painted sliders need semantic information and keyboard behavior supplied by the application. [egui accessibility guide](https://github.com/emilk/egui/blob/main/docs/accessibility.md) · [egui_kittest](https://docs.rs/egui_kittest/0.37.0/egui_kittest/) · [Iced accessibility issue](https://github.com/iced-rs/iced/issues/552)

### Losses and work required

The current Iced widget tree, styling functions, `Task` return values, subscriptions, window IDs, and advanced slider wrapper must be replaced. egui presents widgets during UI passes and commonly mutates values through widget calls. Preserving the repository's architecture would require the UI layer to collect intents and dispatch them through an explicit transition/effect boundary. File opens, persistence, and playback setup must remain outside that rendering pass. egui can perform multiple passes, so one-shot effects need particular care. [egui model and integration documentation](https://docs.rs/egui/0.37.0/egui/) · [Current messages](src/app/messages.rs) · [Current effects](src/app/effects.rs)

The most substantial eframe mismatch is window lifetime. Its root viewport normally cannot close without terminating the application. The Player treats all visible playback windows as peers and keeps a windowless macOS process alive. A hidden root with visible child viewports is a possible design to investigate, but it needs proof with Dock activation, application switching, Finder opens, minimization, and shutdown. eframe 0.37 documents `App::logic` running for a hidden root when repaint is requested, while rendering requires additional handling such as `RequestPaintWhileHidden`. The prototype must establish which callback owns deferred viewport creation and updates. A custom egui/winit integration would add substantially more shell ownership if eframe cannot satisfy these requirements. [egui viewport documentation](https://docs.rs/egui/0.37.0/egui/viewport/) · [eframe App lifecycle](https://docs.rs/eframe/latest/eframe/trait.App.html)

Viewport choice also affects redraw cost. Immediate child viewports have coupled repainting. Deferred viewports repaint independently and introduce communication constraints. The Player should favor independent redraw where practical, while retaining one authoritative owner for each playback session. This design deserves testing with several paused windows and one playing window. [egui viewport documentation](https://docs.rs/egui/0.37.0/egui/viewport/)

The macOS title-bar tooltip needs a native handle for each player window. Verify access for deferred child viewports specifically, because their UI callback differs from the root application's `Frame` callback. A root-window handle alone cannot implement every child's tooltip. [eframe Frame](https://docs.rs/eframe/latest/eframe/struct.Frame.html) · [Deferred viewport callback](https://docs.rs/egui/latest/egui/struct.Context.html#method.show_viewport_deferred) · [Current title tooltip adapter](src/app/effects.rs)

Start with egui's slider interaction and test whether styling alone can match. The built-in slider exposes step size, handle shape, and fill, while the Player also needs an exact rail split, hover-only timeline handle, and different cursors for the rail and handle. Custom painting may be needed for those details. egui's context zoom is global, so preserve the Player's per-window zoom with window-local layout and hit testing. [egui Slider](https://docs.rs/egui/0.37.0/egui/widgets/struct.Slider.html) · [egui Context zoom](https://docs.rs/egui/latest/egui/struct.Context.html#method.zoom_factor) · [Player zoom hook](src/app/mod.rs)

Both ports should verify font family, baseline, glyph antialiasing, SVG edges, and pixel rounding at the same OS, display scale, and app zoom. Iced uses a sans-serif default here. Matching the font face and numerical dimensions still leaves rasterization and compositing differences to measure. Define whether exact means byte-identical client pixels or a visual match that tolerates small differences at antialiased edges. Compare OS-managed chrome on the same OS build as well. [Iced settings](https://docs.rs/iced/0.14.0/iced/struct.Settings.html) · [Player view](src/app/view.rs)

## GPUI gains and losses

### Gains

GPUI's CSS-inspired styling is convenient for explicit widths, heights, gaps, alignment, colors, and typography. Its SVG element can reuse the current assets, and its canvas/custom-element APIs offer enough control for the small sliders. It therefore has a credible route to the current appearance without adopting another component library's visual defaults. [Styled API](https://docs.rs/gpui/0.2.2/gpui/trait.Styled.html) · [SVG element](https://docs.rs/gpui/0.2.2/gpui/fn.svg.html) · [Canvas](https://docs.rs/gpui/0.2.2/gpui/fn.canvas.html)

The application object owns window creation, menu setup, key bindings, file prompts, and background execution facilities. Current upstream has a quit policy that defaults to staying open with zero windows on macOS and exiting after the final window closes elsewhere. Its macOS backend also has file-URL and Dock reopen callbacks. These APIs could replace parts of the existing shell, subject to testing cold and warm Finder opens and the native menus. Each GPUI window exposes a native handle for integrations such as the title tooltip. [GPUI App API](https://docs.rs/gpui/0.2.2/gpui/struct.App.html) · [Upstream quit policy](https://github.com/zed-industries/zed/blob/main/crates/gpui/src/app.rs) · [macOS backend](https://github.com/zed-industries/zed/blob/main/crates/gpui_macos/src/platform.rs) · [GPUI Window API](https://docs.rs/gpui/0.2.2/gpui/struct.Window.html)

GPUI's entities and contexts provide explicit state ownership, observation, events, and asynchronous tasks. An entity per playback window with a separate application controller would fit this app. The existing semantic commands and playback service could remain behind that shell. Author could use the same patterns for documents and custom graphics. [GPUI Context API](https://docs.rs/gpui/0.2.2/gpui/struct.Context.html) · [GPUI architecture documentation](https://docs.rs/gpui/0.2.2/gpui/)

### Losses and work required

GPUI introduces a different ownership and notification model. A view renders through a framework context, and changes must notify the appropriate observers/views. Porting requires learning that model, translating tasks and subscriptions, and managing callback/subscription lifetime. Domain state should remain independently testable to avoid coupling playback decisions to framework entities. This is an architectural inference from GPUI's documented entity and context model. [GPUI architecture documentation](https://docs.rs/gpui/0.2.2/gpui/)

Version selection is a material cost. Research found published `gpui` documentation at 0.2.2 and newer upstream documentation using a separate `gpui_platform` entry point. An upstream publication issue records the mismatch between published and git APIs. A migration must choose an exact release or git revision and use matching examples, platform crates, and component libraries. The upstream project explicitly warns of frequent breaking changes before 1.0. [Published GPUI documentation](https://docs.rs/gpui/0.2.2/gpui/) · [Publication issue](https://github.com/zed-industries/zed/issues/66275) · [Upstream README](https://github.com/zed-industries/zed/blob/main/crates/gpui/README.md)

Current upstream documents macOS Metal, Linux/FreeBSD X11 and Wayland, and Windows Win32/DirectWrite. The published 0.2.2 manifest also has Windows-specific dependencies. GPUI's macOS build instructions call for Xcode and Metal tooling. For each stack, test the chosen renderer and dependencies on the installed build, especially macOS 11, Windows ARM64, and the intended Linux display backends. Zed's installer requirements describe the editor and serve only as context for this check. [Upstream platform setup](https://github.com/zed-industries/zed/blob/main/crates/gpui/README.md) · [Published package manifest](https://docs.rs/crate/gpui/0.2.2/source/Cargo.toml) · [Zed system requirements](https://zed.dev/docs/installation)

Current upstream integrates AccessKit and documents element IDs, roles, properties, and action handling. Verify that the chosen dependency revision includes this support, and test the custom controls with VoiceOver, NVDA, and Orca. [GPUI AccessKit merge](https://github.com/zed-industries/zed/pull/56065) · [GPUI accessibility implementation guide](https://github.com/zed-industries/zed/blob/main/crates/gpui/src/_accessibility.rs)

GPUI core provides rendering and application primitives. A larger Author rewrite may benefit from a component library for forms, lists, docking, and editing. GPUI Kit is one available ecosystem option, with styled components and an unstyled behavior layer, but adds its own version and integration choices. Its default visual design would still need adaptation to preserve Proteus's appearance. [GPUI Kit repository](https://github.com/longbridge/gpui-kit)

## Performance and resource use

The current Player requests playback refreshes at 100 ms during steady playback and 33 ms during active control overrides or briefly after a playback command. Once settled, paused and hibernated players skip playback polling. Maintenance and native-menu polling have separate schedules. This limits the idle work a GUI rewrite could remove. [Current scheduler and lifecycle](src/app/state.rs) · [Subscription construction](src/app/mod.rs)

egui supports requesting redraws on demand and scheduled redraws. Its immediate UI work runs again on relevant UI passes. GPUI exposes notification and next-frame facilities. Either can waste resources if playback polling or frame requests run continuously when unnecessary. Preserve the current activity policy in either port and measure UI work separately from decoder/audio threads. [egui Context repaint APIs](https://docs.rs/egui/latest/egui/struct.Context.html) · [GPUI Context](https://docs.rs/gpui/0.2.2/gpui/struct.Context.html)

Iced already provides a wgpu renderer and a Tiny Skia software fallback in the current configuration. A port would need to establish what happens on machines where its preferred renderer fails. eframe offers wgpu and optional Glow. Compare release builds on the same hardware, audio file, window count, and scale, and record the backend each uses. CPU, memory, startup, package size, build time, and playback latency remain open measurements. [Current dependencies](Cargo.toml) · [Iced renderer source](https://docs.rs/crate/iced_renderer/0.14.0/source/src/lib.rs) · [eframe features](https://docs.rs/crate/eframe/latest/features) · [Playback adapter](src/playback.rs)

## Architecture shared by both applications

Using one toolkit enables shared UI components and shell experience. The strongest shared boundaries can also be implemented while the applications use different toolkits.

| Shared area | Suggested responsibility |
| --- | --- |
| Playback and media services | Typed commands, status snapshots, errors, loading, shutdown |
| Application conventions | Recent files, file filters, shortcuts, time formatting, logging |
| Visual specification | Colors, spacing, icon assets, control geometry |
| Toolkit integration | Window routing, repaint policy, menu/dialog adapters, focus |
| Application state | Player sessions and Author documents with explicit request ownership |

Keep Author's project/export model separate from the Player's lightweight session state. Preserve stale-result protection and per-window ownership when adapting asynchronous work. Existing `playback.rs`, helpers, and recent-file storage provide useful starting boundaries. Iced types currently reach into state/effect orchestration, so that code needs deliberate adaptation. [Player state](src/app/state.rs) · [Recent-file store](src/app/recent_files_store.rs) · [Author migration proposal](../proteus-author/NATIVE_RUST_MIGRATION.md)

## Decision prototype and acceptance criteria

Use the Player as a small shell prototype alongside Author's editor prototype. If Author follows its current egui plan, start with egui/eframe 0.37 and wgpu and pin matching dependencies. eframe 0.37 declares Rust 1.95 and its renderer integration depends on wgpu 30. [eframe manifest](https://docs.rs/crate/eframe/latest/source/Cargo.toml) · [egui-wgpu dependencies](https://docs.rs/crate/egui-wgpu/0.37.0)

1. Capture the current installed Player at default and adjusted zoom on each OS. Include empty, playing, paused, estimated duration, error, hover, and drag states. Compare dimensions, positions, fonts, colors, SVGs, title bar, and cursors through screenshot diffs and manual review. Zoom one window while a second stays at its original scale.
2. Open two files, close the first window, and continue using the second. Close all windows on macOS and compare Dock activation, menu commands, and Finder open behavior against the installed Iced build. Exercise Finder opens during launch and while dialogs are active. Verify focused-window command routing, the title tooltip for each window, and canceled dialogs.
3. Preserve startup `--open`, recent files, file associations, menu shortcuts, volume/seek precision, zoom, error reporting, hibernation/resume, and playback cleanup.
4. Compare release-build startup, idle CPU, paused CPU, memory, and active interaction with one and several windows. Include long audio playback and repeated seeking to detect dropouts and scheduling problems.
5. Test keyboard access and screen-reader names/actions for all icon buttons and both sliders. Test actual installed builds on the six release targets, including macOS minimum-version compatibility.

If eframe fails the peer-window or macOS lifecycle tests at acceptable complexity, GPUI becomes the next candidate. Run the same tests using one pinned GPUI revision and matching platform dependencies. Choose GPUI for both applications only after its Author prototype also proves waveform editing, forms, accessibility, and the supported release matrix. If those costs outweigh the sharing benefit, retain Iced in Player and share the Rust services and design specification.
