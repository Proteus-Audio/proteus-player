use std::collections::HashMap;
use std::path::PathBuf;
use std::time::{Duration, Instant};

use iced::task::Task;
use iced::window;

#[cfg(not(target_os = "macos"))]
use crate::app::effects::request_open_dialog;
use crate::app::effects::{open_player_window, set_macos_app_icon_from_bytes, show_about_dialog};
use crate::app::icons::IconSet;
use crate::app::memory::MemorySampler;
use crate::app::messages::Message;
use crate::native_menu::{MenuAction, NativeMenu};
use crate::playback::{PlaybackController, PlaybackLoadError};

const ACTIVE_PLAYBACK_TICK: Duration = Duration::from_millis(100);
const ACTIVE_CONTROL_TICK: Duration = Duration::from_millis(33);
const PLAYBACK_COMMAND_TICK: Duration = Duration::from_millis(33);
const PLAYBACK_COMMAND_SETTLE_FOR: Duration = Duration::from_secs(2);
const FAST_MAINTENANCE_TICK: Duration = Duration::from_millis(250);
const IDLE_MAINTENANCE_TICK: Duration = Duration::from_secs(1);
const NATIVE_MENU_TICK: Duration = Duration::from_millis(250);
const WINDOW_IDLE_AFTER: Duration = Duration::from_secs(60);
const WINDOW_HIBERNATE_AFTER: Duration = Duration::from_secs(15 * 60);

#[derive(Debug, Clone, Copy)]
enum FilePickTarget {
    NewWindow,
    OpenCommand { window_id: window::Id },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum WindowLifecycle {
    Active,
    Idle,
    Hibernated,
}

pub(crate) struct PlayerWindowState {
    pub(crate) playback: PlaybackController,
    pub(crate) current_time_percent: f64,
    pub(crate) duration: Option<f64>,
    pub(crate) duration_is_estimated: bool,
    pub(crate) current_time: f64,
    pub(crate) volume_percent: f32,
    pub(crate) playing: bool,
    pub(crate) last_error: Option<String>,
    pub(crate) zoom_factor: f64,
    pub(crate) window_title: String,
    pending_title_tooltip: Option<String>,
    pub(crate) menu_open: bool,
    timeline_override_until: Option<Instant>,
    volume_override_until: Option<Instant>,
    playback_command_refresh_until: Option<Instant>,
    optimistic_playing_until: Option<Instant>,
    lifecycle: WindowLifecycle,
    last_user_activity_at: Instant,
    last_status_refresh_at: Option<Instant>,
}

impl PlayerWindowState {
    fn new(path: Option<PathBuf>) -> Self {
        let now = Instant::now();
        let mut window = Self {
            playback: PlaybackController::new(),
            current_time_percent: 0.0,
            duration: None,
            duration_is_estimated: false,
            current_time: 0.0,
            volume_percent: 100.0,
            playing: false,
            last_error: None,
            zoom_factor: 1.0,
            window_title: "Proteus Player".to_owned(),
            pending_title_tooltip: None,
            menu_open: false,
            timeline_override_until: None,
            volume_override_until: None,
            playback_command_refresh_until: None,
            optimistic_playing_until: None,
            lifecycle: WindowLifecycle::Active,
            last_user_activity_at: now,
            last_status_refresh_at: None,
        };

        if let Some(path) = path {
            let _ = window.load(path);
        }

        window
    }

    fn load(&mut self, path: PathBuf) -> bool {
        match self.playback.load(&path) {
            Ok(()) => {
                self.last_error = None;
                self.lifecycle = WindowLifecycle::Active;
                self.mark_user_activity();
                self.refresh_status();
                if let Some(name) = path.file_name().and_then(|n| n.to_str()) {
                    self.window_title = name.to_owned();
                    self.pending_title_tooltip = Some(name.to_owned());
                }
                true
            }
            Err(err @ PlaybackLoadError::UnsupportedFormat { .. }) => {
                self.last_error = Some(err.to_string());
                false
            }
            Err(err) => {
                self.last_error = Some(format!("Failed to load file: {err}"));
                false
            }
        }
    }

    fn refresh_status(&mut self) {
        if self.lifecycle == WindowLifecycle::Hibernated {
            return;
        }

        let status = self.playback.status();
        let now = Instant::now();

        self.duration = status.duration;
        self.duration_is_estimated = status.duration_is_estimated;
        self.current_time = status.time;
        self.playing = status.playing
            || (self.playing
                && self
                    .optimistic_playing_until
                    .is_some_and(|deadline| now < deadline));
        self.last_status_refresh_at = Some(now);

        if status.playing {
            self.lifecycle = WindowLifecycle::Active;
            self.optimistic_playing_until = None;
        }

        if self
            .timeline_override_until
            .is_none_or(|deadline| now >= deadline)
        {
            self.current_time_percent = status
                .duration
                .filter(|duration| *duration > 0.0)
                .map(|duration| (status.time / duration * 100.0).clamp(0.0, 100.0))
                .unwrap_or(0.0);
            self.timeline_override_until = None;
        }

        if self
            .volume_override_until
            .is_none_or(|deadline| now >= deadline)
        {
            self.volume_percent = (status.volume * 100.0).clamp(0.0, 100.0);
            self.volume_override_until = None;
        }
    }

    pub(crate) fn set_timeline_percent(&mut self, percent: f64) {
        self.mark_playback_command_activity();
        self.current_time_percent = percent;
        self.timeline_override_until = Some(Instant::now() + Duration::from_millis(250));

        if let Some(duration) = self.duration.filter(|_| !self.duration_is_estimated) {
            let position = duration * percent / 100.0;
            self.current_time = position;
            if self.ensure_active_player() {
                self.playback.seek(position);
                self.refresh_status();
            }
        }
    }

    pub(crate) fn set_volume_percent(&mut self, percent: f32) {
        self.mark_playback_command_activity();
        self.volume_percent = percent;
        self.volume_override_until = Some(Instant::now() + Duration::from_millis(250));
        if self.ensure_active_player() {
            self.playback.set_volume(percent / 100.0);
            self.refresh_status();
        }
    }

    pub(crate) fn is_empty(&self) -> bool {
        !self.playback.is_loaded()
    }

    pub(crate) fn load_path(&mut self, path: PathBuf) -> bool {
        self.load(path)
    }

    pub(crate) fn play_pause(&mut self) {
        let should_play = !self.playing;
        self.mark_playback_command_activity();
        if self.ensure_active_player() {
            self.playback.play_pause();
            if should_play {
                self.playing = true;
                self.lifecycle = WindowLifecycle::Active;
                self.optimistic_playing_until = Some(Instant::now() + PLAYBACK_COMMAND_SETTLE_FOR);
            } else {
                self.optimistic_playing_until = None;
                self.refresh_status();
                self.playing = false;
            }
        }
    }

    pub(crate) fn reset(&mut self) {
        self.mark_playback_command_activity();
        if self.ensure_active_player() {
            self.playback.reset();
            self.refresh_status();
            self.playing = false;
            self.optimistic_playing_until = None;
        }
    }

    pub(crate) fn shuffle(&mut self) {
        self.mark_playback_command_activity();
        if self.ensure_active_player() {
            self.playback.shuffle();
            self.refresh_status();
        }
    }

    pub(crate) fn seek_by(&mut self, offset_seconds: f64) {
        self.mark_playback_command_activity();
        if self.ensure_active_player() {
            self.playback.seek_by(offset_seconds);
            self.refresh_status();
        }
    }

    pub(crate) fn mark_user_activity(&mut self) {
        let now = Instant::now();
        self.last_user_activity_at = now;
        if self.lifecycle != WindowLifecycle::Hibernated {
            self.lifecycle = WindowLifecycle::Active;
        }
    }

    fn mark_playback_command_activity(&mut self) {
        self.mark_user_activity();
        self.playback_command_refresh_until = Some(Instant::now() + PLAYBACK_COMMAND_SETTLE_FOR);
    }

    fn ensure_active_player(&mut self) -> bool {
        if !self.playback.is_loaded() {
            return false;
        }

        match self
            .playback
            .resume(self.current_time, self.volume_percent / 100.0)
        {
            Ok(()) => {
                if self.lifecycle == WindowLifecycle::Hibernated {
                    self.lifecycle = WindowLifecycle::Active;
                }
                self.last_error = None;
                true
            }
            Err(err) => {
                self.last_error = Some(format!("Failed to resume playback: {err}"));
                false
            }
        }
    }

    fn has_active_control_override(&self, now: Instant) -> bool {
        self.timeline_override_until
            .is_some_and(|deadline| now < deadline)
            || self
                .volume_override_until
                .is_some_and(|deadline| now < deadline)
    }

    fn has_recent_playback_command(&self, now: Instant) -> bool {
        self.playback_command_refresh_until
            .is_some_and(|deadline| now < deadline)
    }

    fn playback_tick_interval(&self, now: Instant) -> Option<Duration> {
        if self.lifecycle == WindowLifecycle::Hibernated || !self.playback.has_active_player() {
            return None;
        }

        if self.has_active_control_override(now) {
            Some(ACTIVE_CONTROL_TICK)
        } else if self.has_recent_playback_command(now) {
            Some(PLAYBACK_COMMAND_TICK)
        } else if self.playing {
            Some(ACTIVE_PLAYBACK_TICK)
        } else {
            None
        }
    }

    fn refresh_on_playback_tick(&mut self, now: Instant) {
        if self.playback_tick_interval(now).is_some() {
            self.refresh_status();
        }
    }

    fn update_lifecycle(&mut self, now: Instant) {
        if self.lifecycle == WindowLifecycle::Hibernated || !self.playback.is_loaded() {
            return;
        }

        if self.playing || self.has_active_control_override(now) {
            self.lifecycle = WindowLifecycle::Active;
            return;
        }

        if self.has_recent_playback_command(now) {
            return;
        }

        let inactive_for = now.duration_since(self.last_user_activity_at);
        if inactive_for >= WINDOW_HIBERNATE_AFTER && self.playback.has_active_player() {
            self.playback.hibernate();
            self.playing = false;
            self.lifecycle = WindowLifecycle::Hibernated;
        } else if inactive_for >= WINDOW_IDLE_AFTER {
            self.lifecycle = WindowLifecycle::Idle;
        }
    }
}

pub(crate) struct ProteusApp {
    pub(crate) windows: HashMap<window::Id, PlayerWindowState>,
    pub(crate) focused_window: Option<window::Id>,
    pub(crate) native_menu: Option<NativeMenu>,
    native_menu_init_attempted: bool,
    app_icon_init_attempted: bool,
    pub(crate) icons: IconSet,
    pub(crate) global_error: Option<String>,
    memory_sampler: Option<MemorySampler>,
    pending_file_pick_target: FilePickTarget,
    file_dialog_generation: u64,
    active_file_dialog_generation: Option<u64>,
    #[cfg(target_os = "macos")]
    macos_open_dialog: Option<crate::app::effects::MacOpenDialog>,
    startup_open_dialog_due_at: Option<Instant>,
    recent_files: Vec<PathBuf>,
    recent_files_generation: u64,
    recent_files_validation_requested: bool,
    recent_files_persist_requested: bool,
    recent_files_persist_in_flight: bool,
}

impl ProteusApp {
    pub(crate) fn new() -> Self {
        Self {
            windows: HashMap::new(),
            focused_window: None,
            native_menu: None,
            native_menu_init_attempted: false,
            app_icon_init_attempted: false,
            icons: IconSet::new(),
            global_error: None,
            memory_sampler: MemorySampler::from_feat(),
            pending_file_pick_target: FilePickTarget::NewWindow,
            file_dialog_generation: 0,
            active_file_dialog_generation: None,
            #[cfg(target_os = "macos")]
            macos_open_dialog: None,
            startup_open_dialog_due_at: None,
            recent_files: Vec::new(),
            recent_files_generation: 0,
            recent_files_validation_requested: false,
            recent_files_persist_requested: false,
            recent_files_persist_in_flight: false,
        }
    }

    pub(crate) fn open_window(&mut self, path: Option<PathBuf>) -> Task<Message> {
        let (window_id, task) = open_player_window();
        let recent_path = path.clone();
        let window_state = PlayerWindowState::new(path);

        if window_state.playback.is_loaded()
            && let Some(path) = recent_path
        {
            self.record_recent_file(path);
        }

        self.windows.insert(window_id, window_state);
        self.focused_window = Some(window_id);
        self.log_memory_event("window_opened");

        task.map(Message::WindowOpened)
    }

    pub(crate) fn close_window_state(&mut self, window_id: window::Id) {
        if let Some(mut window) = self.windows.remove(&window_id) {
            window.playback.shutdown();
        }

        if self.focused_window == Some(window_id) {
            self.focused_window = self.windows.keys().next().copied();
        }
        self.log_memory_event("window_closed");
    }

    pub(crate) fn ensure_native_menu(&mut self) {
        if self.native_menu_init_attempted {
            return;
        }

        self.native_menu_init_attempted = true;
        match NativeMenu::install() {
            Ok(menu) => {
                self.native_menu = Some(menu);
            }
            Err(err) => {
                self.global_error = Some(format!("Failed to install native menu: {err}"));
            }
        }
    }

    pub(crate) fn ensure_app_icon(&mut self) {
        if self.app_icon_init_attempted {
            return;
        }

        self.app_icon_init_attempted = true;
        if let Err(err) = set_macos_app_icon_from_bytes() {
            self.global_error = Some(format!("Failed to set app icon: {err}"));
        }
    }

    pub(crate) fn playback_tick_interval(&self) -> Option<Duration> {
        let now = Instant::now();
        self.windows
            .values()
            .filter_map(|window| window.playback_tick_interval(now))
            .min()
    }

    pub(crate) fn maintenance_tick_interval(&self) -> Duration {
        if self.startup_open_dialog_due_at.is_some()
            || !self.native_menu_init_attempted
            || !self.app_icon_init_attempted
        {
            FAST_MAINTENANCE_TICK
        } else {
            IDLE_MAINTENANCE_TICK
        }
    }

    pub(crate) fn native_menu_tick_interval(&self) -> Option<Duration> {
        self.native_menu.as_ref().map(|_| NATIVE_MENU_TICK)
    }

    pub(crate) fn refresh_playback_windows(&mut self) {
        let now = Instant::now();
        for window in self.windows.values_mut() {
            window.refresh_on_playback_tick(now);
        }
    }

    pub(crate) fn run_window_lifecycle_maintenance(&mut self) {
        let now = Instant::now();
        for window in self.windows.values_mut() {
            window.update_lifecycle(now);
        }
        self.log_memory_tick();
    }

    pub(crate) fn poll_native_menu_actions(&mut self) -> Vec<MenuAction> {
        let mut actions = Vec::new();
        if let Some(menu) = &self.native_menu {
            while let Some(action) = menu.poll_action() {
                actions.push(action);
            }
        }
        actions
    }

    pub(crate) fn take_pending_title_tooltips(&mut self) -> Vec<(window::Id, String)> {
        self.windows
            .iter_mut()
            .filter_map(|(window_id, window)| {
                window
                    .pending_title_tooltip
                    .take()
                    .map(|title| (*window_id, title))
            })
            .collect()
    }

    pub(crate) fn take_recent_files_to_validate(&mut self) -> Option<(u64, Vec<PathBuf>)> {
        if !self.recent_files_validation_requested {
            return None;
        }

        self.recent_files_validation_requested = false;
        Some((self.recent_files_generation, self.recent_files.clone()))
    }

    pub(crate) fn update_recent_files(&mut self, generation: u64, files: Vec<PathBuf>) {
        if generation != self.recent_files_generation {
            return;
        }

        self.recent_files = files;
        self.recent_files_persist_requested = true;
        if let Some(menu) = &mut self.native_menu
            && let Err(err) = menu.set_recent_files(&self.recent_files)
        {
            self.global_error = Some(format!("Failed to update recent-files menu: {err}"));
        }
    }

    pub(crate) fn load_recent_files(&mut self, result: Result<Vec<PathBuf>, String>) {
        let files = match result {
            Ok(files) => files,
            Err(error) => {
                self.global_error = Some(format!("Failed to load recent files: {error}"));
                return;
            }
        };

        let current_files = std::mem::take(&mut self.recent_files);

        for path in files
            .into_iter()
            .rev()
            .chain(current_files.into_iter().rev())
        {
            self.record_recent_file(path);
        }
    }

    pub(crate) fn take_recent_files_to_persist(&mut self) -> Option<(u64, Vec<PathBuf>)> {
        if !self.recent_files_persist_requested || self.recent_files_persist_in_flight {
            return None;
        }

        self.recent_files_persist_requested = false;
        self.recent_files_persist_in_flight = true;
        Some((self.recent_files_generation, self.recent_files.clone()))
    }

    pub(crate) fn recent_files_persisted(&mut self, generation: u64, result: Result<(), String>) {
        self.recent_files_persist_in_flight = false;

        if let Err(error) = result {
            self.global_error = Some(format!("Failed to save recent files: {error}"));
        }

        if generation != self.recent_files_generation {
            self.recent_files_persist_requested = true;
        }
    }

    fn record_recent_file(&mut self, path: PathBuf) {
        const MAX_RECENT_FILES: usize = 10;

        self.recent_files.retain(|recent| recent != &path);
        self.recent_files.insert(0, path);
        self.recent_files.truncate(MAX_RECENT_FILES);
        self.recent_files_generation = self.recent_files_generation.wrapping_add(1);
        self.recent_files_validation_requested = true;
    }

    pub(crate) fn handle_menu_action(&mut self, action: MenuAction) -> Task<Message> {
        match action {
            MenuAction::About => show_about_dialog(),
            MenuAction::NewWindow => self.start_new_window_open_dialog(),
            MenuAction::Open => self.start_open_command_dialog(),
            MenuAction::OpenRecent(path) => self.handle_external_open_path(path),
            MenuAction::ZoomIn => {
                if let Some(window_id) = self.focused_window
                    && let Some(window) = self.windows.get_mut(&window_id)
                {
                    window.zoom_factor = (window.zoom_factor + 0.1).min(2.0);
                }
                Task::none()
            }
            MenuAction::ZoomOut => {
                if let Some(window_id) = self.focused_window
                    && let Some(window) = self.windows.get_mut(&window_id)
                {
                    window.zoom_factor = (window.zoom_factor - 0.1).max(0.5);
                }
                Task::none()
            }
        }
    }

    pub(crate) fn toggle_window_menu(&mut self, window_id: window::Id) {
        if let Some(window) = self.windows.get_mut(&window_id) {
            window.menu_open = !window.menu_open;
        }
    }

    pub(crate) fn close_window_menu(&mut self, window_id: window::Id) {
        if let Some(window) = self.windows.get_mut(&window_id) {
            window.menu_open = false;
        }
    }

    pub(crate) fn set_focused_window(&mut self, window_id: window::Id) {
        self.focused_window = Some(window_id);
        if let Some(window) = self.windows.get_mut(&window_id) {
            window.mark_user_activity();
        }
    }

    pub(crate) fn window_mut(&mut self, window_id: window::Id) -> Option<&mut PlayerWindowState> {
        self.windows.get_mut(&window_id)
    }

    pub(crate) fn start_new_window_open_dialog(&mut self) -> Task<Message> {
        self.start_open_dialog(FilePickTarget::NewWindow)
    }

    pub(crate) fn start_open_command_dialog(&mut self) -> Task<Message> {
        let target = self
            .focused_window
            .map(|window_id| FilePickTarget::OpenCommand { window_id })
            .unwrap_or(FilePickTarget::NewWindow);
        self.start_open_dialog(target)
    }

    #[cfg(not(target_os = "macos"))]
    pub(crate) fn handle_file_picked(
        &mut self,
        generation: u64,
        path: Option<PathBuf>,
    ) -> Task<Message> {
        if self.active_file_dialog_generation != Some(generation) {
            return Task::none();
        }

        self.active_file_dialog_generation = None;
        self.open_picked_path(path)
    }

    #[cfg(target_os = "macos")]
    pub(crate) fn handle_macos_open_dialog_finished(
        &mut self,
        generation: u64,
        accepted: bool,
    ) -> Task<Message> {
        if self.active_file_dialog_generation != Some(generation) {
            return Task::none();
        }

        self.active_file_dialog_generation = None;
        let path = accepted
            .then(|| {
                self.macos_open_dialog
                    .as_ref()
                    .and_then(|dialog| dialog.selected_path())
            })
            .flatten();
        self.macos_open_dialog = None;

        self.open_picked_path(path)
    }

    pub(crate) fn handle_external_open_path(&mut self, path: PathBuf) -> Task<Message> {
        self.startup_open_dialog_due_at = None;
        self.cancel_active_file_dialog();

        if let Some(window_id) = self.focused_window
            && let Some(window) = self.windows.get_mut(&window_id)
            && window.is_empty()
        {
            if window.load_path(path.clone()) {
                self.record_recent_file(path);
            }
            return Task::none();
        }

        self.open_window(Some(path))
    }

    fn start_open_dialog(&mut self, target: FilePickTarget) -> Task<Message> {
        self.pending_file_pick_target = target;
        self.file_dialog_generation = self.file_dialog_generation.wrapping_add(1);
        self.active_file_dialog_generation = Some(self.file_dialog_generation);
        #[cfg(target_os = "macos")]
        {
            let (dialog, task) =
                crate::app::effects::MacOpenDialog::new(self.file_dialog_generation);
            self.macos_open_dialog = Some(dialog);
            task
        }

        #[cfg(not(target_os = "macos"))]
        request_open_dialog(self.file_dialog_generation)
    }

    fn cancel_active_file_dialog(&mut self) {
        if self.active_file_dialog_generation.take().is_some() {
            self.pending_file_pick_target = FilePickTarget::NewWindow;
            #[cfg(target_os = "macos")]
            if let Some(dialog) = self.macos_open_dialog.take() {
                dialog.dismiss();
            }
        }
    }

    fn open_picked_path(&mut self, path: Option<PathBuf>) -> Task<Message> {
        let target = self.pending_file_pick_target;
        self.pending_file_pick_target = FilePickTarget::NewWindow;

        let Some(path) = path else {
            return Task::none();
        };

        match target {
            FilePickTarget::NewWindow => self.open_window(Some(path)),
            FilePickTarget::OpenCommand { window_id } => {
                if let Some(window) = self.windows.get_mut(&window_id)
                    && window.is_empty()
                {
                    if window.load_path(path.clone()) {
                        self.record_recent_file(path);
                    }
                    Task::none()
                } else {
                    self.open_window(Some(path))
                }
            }
        }
    }

    pub(crate) fn schedule_startup_open_dialog(&mut self, delay: Duration) -> Task<Message> {
        self.startup_open_dialog_due_at = Some(Instant::now() + delay);

        Task::none()
    }

    pub(crate) fn maybe_startup_open_dialog_task(&mut self) -> Option<Task<Message>> {
        let due_at = self.startup_open_dialog_due_at?;
        if Instant::now() < due_at {
            return None;
        }

        self.startup_open_dialog_due_at = None;
        let has_loaded_window = self.windows.values().any(|window| !window.is_empty());
        if has_loaded_window {
            None
        } else {
            Some(self.start_open_command_dialog())
        }
    }

    fn log_memory_event(&mut self, reason: &str) {
        let windows = self.windows.len();
        let loaded_players = self
            .windows
            .values()
            .filter(|window| window.playback.is_loaded())
            .count();
        if let Some(sampler) = &mut self.memory_sampler {
            sampler.log_event(reason, windows, loaded_players);
        }
    }

    fn log_memory_tick(&mut self) {
        let windows = self.windows.len();
        let loaded_players = self
            .windows
            .values()
            .filter(|window| window.playback.is_loaded())
            .count();
        if let Some(sampler) = &mut self.memory_sampler {
            sampler.maybe_log_periodic(windows, loaded_players);
        }
    }
}
