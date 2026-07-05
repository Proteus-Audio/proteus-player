mod effects;
mod helpers;
mod icons;
mod memory;
mod messages;
mod recent_files_store;
mod state;
mod styles;
mod view;
mod widgets;

use std::path::PathBuf;
use std::time::Duration;

use iced::event;
use iced::keyboard;
use iced::task::Task;
use iced::{Subscription, Theme, daemon, time, window};

use crate::app::helpers::handle_key_press;
use crate::app::messages::Message;
use crate::app::state::ProteusApp;

pub fn install_startup_integrations() {
    let _ = effects::ensure_macos_open_file_handler();
}

pub fn run(initial_path: Option<PathBuf>) -> iced::Result {
    daemon(
        move || {
            let mut app = ProteusApp::new();
            let task = initial_boot_task(&mut app, initial_path.clone());
            (app, task)
        },
        update,
        view::view,
    )
    .subscription(subscription)
    .theme(app_theme)
    .title(app_title)
    .scale_factor(app_scale_factor)
    .run()
}

fn update(state: &mut ProteusApp, message: Message) -> Task<Message> {
    match message {
        Message::PlaybackTick => {
            state.refresh_playback_windows();
            Task::none()
        }
        Message::MaintenanceTick => {
            state.ensure_app_icon();
            state.ensure_native_menu();
            state.run_window_lifecycle_maintenance();

            let mut tasks = Vec::new();

            for (window_id, title) in state.take_pending_title_tooltips() {
                tasks.push(effects::set_window_title_tooltip(window_id, title));
            }

            if let Some((generation, files)) = state.take_recent_files_to_validate() {
                tasks.push(
                    effects::filter_existing_files(files)
                        .map(move |files| Message::RecentFilesValidated { generation, files }),
                );
            }

            if let Some((generation, files)) = state.take_recent_files_to_persist() {
                tasks.push(effects::persist_recent_files(generation, files));
            }

            if let Err(err) = effects::ensure_macos_open_file_handler() {
                state.global_error = Some(format!("Failed to install file-open handler: {err}"));
            }

            let opened_paths = effects::take_macos_opened_files();
            for path in opened_paths {
                tasks.push(state.handle_external_open_path(path));
            }

            if let Some(task) = state.maybe_startup_open_dialog_task() {
                tasks.push(task);
            }

            Task::batch(tasks)
        }
        Message::NativeMenuTick => {
            let actions = state.poll_native_menu_actions();
            Task::batch(
                actions
                    .into_iter()
                    .map(|action| state.handle_menu_action(action)),
            )
        }
        Message::WindowOpened(window_id) | Message::WindowFocused(window_id) => {
            state.set_focused_window(window_id);
            Task::none()
        }
        Message::WindowCloseRequested(window_id) => {
            state.close_window_state(window_id);
            window::close(window_id)
        }
        Message::WindowClosed(window_id) => {
            state.close_window_state(window_id);
            if state.windows.is_empty() {
                if should_exit_on_last_window_close() {
                    iced::exit()
                } else {
                    Task::none()
                }
            } else {
                Task::none()
            }
        }
        Message::TimelineChanged { window_id, percent } => {
            if let Some(window) = state.window_mut(window_id) {
                window.set_timeline_percent(percent);
            }
            Task::none()
        }
        Message::VolumeChanged { window_id, percent } => {
            if let Some(window) = state.window_mut(window_id) {
                window.set_volume_percent(percent);
            }
            Task::none()
        }
        Message::PlayPausePressed(window_id) | Message::PlayPauseShortcut(window_id) => {
            if let Some(window) = state.window_mut(window_id) {
                window.play_pause();
            }
            Task::none()
        }
        Message::ResetPressed(window_id) => {
            if let Some(window) = state.window_mut(window_id) {
                window.reset();
            }
            Task::none()
        }
        Message::ShufflePressed(window_id) => {
            if let Some(window) = state.window_mut(window_id) {
                window.shuffle();
            }
            Task::none()
        }
        Message::NewWindowShortcut(window_id) => {
            state.set_focused_window(window_id);
            state.start_new_window_open_dialog()
        }
        Message::OpenShortcut(window_id) => {
            state.set_focused_window(window_id);
            state.start_open_command_dialog()
        }
        #[cfg(not(target_os = "macos"))]
        Message::FilePicked { generation, path } => state.handle_file_picked(generation, path),
        #[cfg(target_os = "macos")]
        Message::MacOpenDialogFinished {
            generation,
            accepted,
        } => state.handle_macos_open_dialog_finished(generation, accepted),
        Message::RecentFilesLoaded(result) => {
            state.load_recent_files(result);
            Task::none()
        }
        Message::RecentFilesValidated { generation, files } => {
            state.update_recent_files(generation, files);
            Task::none()
        }
        Message::RecentFilesPersisted { generation, result } => {
            state.recent_files_persisted(generation, result);
            Task::none()
        }
        Message::SeekByShortcut { window_id, offset } => {
            if let Some(window) = state.window_mut(window_id) {
                window.seek_by(offset);
            }
            Task::none()
        }
        Message::ZoomInShortcut(window_id) => {
            if let Some(window) = state.window_mut(window_id) {
                window.zoom_factor = (window.zoom_factor + 0.1).min(2.0);
            }
            Task::none()
        }
        Message::ZoomOutShortcut(window_id) => {
            if let Some(window) = state.window_mut(window_id) {
                window.zoom_factor = (window.zoom_factor - 0.1).max(0.5);
            }
            Task::none()
        }
        Message::_ToggleWindowMenu(window_id) => {
            state.set_focused_window(window_id);
            state.toggle_window_menu(window_id);
            Task::none()
        }
        Message::_WindowMenuAction { window_id, action } => {
            state.set_focused_window(window_id);
            state.close_window_menu(window_id);
            state.handle_menu_action(action)
        }
        Message::CloseWindowShortcut(window_id) => {
            state.close_window_state(window_id);
            window::close(window_id)
        }
        Message::Noop => Task::none(),
    }
}

fn subscription(state: &ProteusApp) -> Subscription<Message> {
    let mut subscriptions = Vec::new();

    if let Some(interval) = state.playback_tick_interval() {
        subscriptions.push(time::every(interval).map(|_| Message::PlaybackTick));
    }

    subscriptions
        .push(time::every(state.maintenance_tick_interval()).map(|_| Message::MaintenanceTick));

    if let Some(interval) = state.native_menu_tick_interval() {
        subscriptions.push(time::every(interval).map(|_| Message::NativeMenuTick));
    }

    subscriptions.push(window::close_requests().map(Message::WindowCloseRequested));
    subscriptions.push(window::close_events().map(Message::WindowClosed));
    subscriptions.push(event::listen_with(
        |event, _status, window_id| match event {
            iced::Event::Keyboard(keyboard::Event::KeyPressed {
                key,
                modifiers,
                repeat,
                ..
            }) if !repeat => handle_key_press(window_id, key, modifiers),
            iced::Event::Window(window::Event::Focused) => Some(Message::WindowFocused(window_id)),
            _ => None,
        },
    ));

    Subscription::batch(subscriptions)
}

fn app_theme(_state: &ProteusApp, _window_id: window::Id) -> Theme {
    Theme::Dark
}

fn initial_boot_task(state: &mut ProteusApp, initial_path: Option<PathBuf>) -> Task<Message> {
    let startup_task = match initial_path {
        Some(path) => state.open_window(Some(path)),
        None if cfg!(target_os = "macos") => {
            let opened_paths = effects::take_macos_opened_files();
            if opened_paths.is_empty() {
                state.schedule_startup_open_dialog(Duration::from_millis(350))
            } else {
                let mut tasks = Vec::with_capacity(opened_paths.len());
                for path in opened_paths {
                    tasks.push(state.handle_external_open_path(path));
                }
                Task::batch(tasks)
            }
        }
        None => state.open_window(None),
    };

    Task::batch([effects::load_recent_files(), startup_task])
}

fn should_exit_on_last_window_close() -> bool {
    !cfg!(target_os = "macos")
}

fn app_title(state: &ProteusApp, window_id: window::Id) -> String {
    state
        .windows
        .get(&window_id)
        .map(|window| window.window_title.clone())
        .unwrap_or_else(|| "Proteus Player".to_owned())
}

fn app_scale_factor(state: &ProteusApp, window_id: window::Id) -> f32 {
    state
        .windows
        .get(&window_id)
        .map(|window| window.zoom_factor as f32)
        .unwrap_or(1.0)
}
