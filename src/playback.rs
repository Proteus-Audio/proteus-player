#[cfg(feature = "with-player")]
use std::collections::HashMap;
use std::fmt;
use std::path::{Path, PathBuf};

use anyhow::{Error, anyhow};
#[cfg(feature = "with-player")]
use proteus_lib::playback::player::Player;
#[cfg(feature = "with-player")]
use proteus_lib::tools::decode::check_audio_file_supported;

#[derive(Debug)]
pub enum PlaybackLoadError {
    #[cfg_attr(not(feature = "with-player"), allow(dead_code))]
    UnsupportedFormat {
        file_name: String,
    },
    Other(Error),
}

impl PlaybackLoadError {
    fn other(error: impl Into<Error>) -> Self {
        Self::Other(error.into())
    }
}

impl fmt::Display for PlaybackLoadError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::UnsupportedFormat { file_name } => {
                write!(f, "{file_name} is in an unsupported format")
            }
            Self::Other(error) => error.fmt(f),
        }
    }
}

impl std::error::Error for PlaybackLoadError {}

#[derive(Debug, Clone, Copy)]
pub struct PlaybackStatus {
    pub duration: Option<f64>,
    pub duration_is_estimated: bool,
    pub time: f64,
    pub volume: f32,
    pub playing: bool,
}

pub struct PlaybackController {
    #[cfg(feature = "with-player")]
    player: Option<Player>,
    #[cfg(not(feature = "with-player"))]
    player: Option<()>,
    current_path: Option<PathBuf>,
}

impl PlaybackController {
    pub fn new() -> Self {
        Self {
            player: None,
            current_path: None,
        }
    }

    pub fn load(&mut self, path: &Path) -> Result<(), PlaybackLoadError> {
        preflight_supported_format(path)?;

        // Drop any existing player before replacing it.
        self.shutdown();

        #[cfg(feature = "with-player")]
        {
            let path_string = path
                .to_str()
                .ok_or_else(|| PlaybackLoadError::other(anyhow!("path contains invalid UTF-8")))?
                .to_owned();

            let extension = path
                .extension()
                .and_then(|ext| ext.to_str())
                .map(str::to_ascii_lowercase);
            let player = match extension.as_deref() {
                Some("prot") | Some("mka") => Player::new(&path_string),
                _ => Player::new_from_file_paths_legacy(vec![vec![path_string.clone()]]),
            };

            player.set_max_sink_chunks(30);

            self.player = Some(player);
            self.current_path = Some(path.to_path_buf());
            Ok(())
        }

        #[cfg(not(feature = "with-player"))]
        {
            let _ = path
                .to_str()
                .ok_or_else(|| PlaybackLoadError::other(anyhow!("path contains invalid UTF-8")))?;
            self.player = None;
            self.current_path = Some(path.to_path_buf());
            Ok(())
        }
    }

    pub fn status(&self) -> PlaybackStatus {
        #[cfg(feature = "with-player")]
        {
            match &self.player {
                Some(player) => {
                    let runtime_duration = player.get_duration();
                    let (duration, duration_is_estimated) = if is_valid_duration(runtime_duration) {
                        (Some(runtime_duration), false)
                    } else {
                        initial_duration(player, self.current_path.as_deref())
                    };

                    PlaybackStatus {
                        duration,
                        duration_is_estimated,
                        time: player.get_time(),
                        volume: player.get_volume(),
                        playing: player.is_playing(),
                    }
                }
                None => PlaybackStatus {
                    duration: None,
                    duration_is_estimated: false,
                    time: 0.0,
                    volume: 1.0,
                    playing: false,
                },
            }
        }

        #[cfg(not(feature = "with-player"))]
        {
            PlaybackStatus {
                duration: None,
                duration_is_estimated: false,
                time: 0.0,
                volume: 1.0,
                playing: false,
            }
        }
    }

    pub fn play_pause(&mut self) {
        #[cfg(feature = "with-player")]
        {
            let Some(player) = &mut self.player else {
                return;
            };

            if player.is_playing() {
                player.pause();
            } else {
                player.play();
            }
        }
    }

    pub fn stop(&mut self) {
        #[cfg(feature = "with-player")]
        {
            let Some(player) = &mut self.player else {
                return;
            };

            player.stop();
            player.refresh_tracks();
        }
    }

    pub fn shutdown(&mut self) {
        #[cfg(feature = "with-player")]
        if let Some(player) = &self.player {
            player.stop();
        }

        self.player = None;
        self.current_path = None;
    }

    pub fn hibernate(&mut self) {
        #[cfg(feature = "with-player")]
        if let Some(player) = &self.player {
            player.stop();
        }

        self.player = None;
    }

    pub fn resume(&mut self, position_seconds: f64, volume: f32) -> Result<(), PlaybackLoadError> {
        if self.player.is_some() {
            return Ok(());
        }

        let path = self
            .current_path
            .clone()
            .ok_or_else(|| PlaybackLoadError::other(anyhow!("no file is loaded")))?;

        self.load(&path)?;
        self.seek(position_seconds);
        self.set_volume(volume);
        Ok(())
    }

    pub fn reset(&mut self) {
        self.stop();
    }

    pub fn shuffle(&mut self) {
        #[cfg(feature = "with-player")]
        {
            if let Some(player) = &mut self.player {
                player.refresh_tracks();
            }
        }
    }

    pub fn seek(&mut self, position_seconds: f64) {
        #[cfg(not(feature = "with-player"))]
        let _ = position_seconds;

        #[cfg(feature = "with-player")]
        {
            if let Some(player) = &mut self.player {
                player.seek(position_seconds.max(0.0));
            }
        }
    }

    pub fn seek_by(&mut self, offset_seconds: f64) {
        let status = self.status();
        let duration = status.duration.unwrap_or(f64::INFINITY);
        let next = (status.time + offset_seconds).clamp(0.0, duration);
        self.seek(next);
    }

    pub fn set_volume(&mut self, volume: f32) {
        #[cfg(not(feature = "with-player"))]
        let _ = volume;

        #[cfg(feature = "with-player")]
        {
            if let Some(player) = &mut self.player {
                player.set_volume(volume.clamp(0.0, 1.0));
            }
        }
    }

    pub fn is_loaded(&self) -> bool {
        self.current_path.is_some()
    }

    pub fn has_active_player(&self) -> bool {
        self.player.is_some()
    }
}

#[cfg(feature = "with-player")]
fn initial_duration(player: &Player, path: Option<&Path>) -> (Option<f64>, bool) {
    let info = player.audio_info();

    if path.is_some_and(is_prot_file) {
        let schedule = player.get_shuffle_schedule();
        if let Some(duration) = scheduled_duration(&info.duration_map, &info.file_paths, &schedule)
        {
            return (Some(duration), false);
        }

        return (average_duration(&info.duration_map), true);
    }

    (longest_duration(&info.duration_map), false)
}

#[cfg(feature = "with-player")]
fn is_prot_file(path: &Path) -> bool {
    path.extension()
        .and_then(|extension| extension.to_str())
        .is_some_and(|extension| extension.eq_ignore_ascii_case("prot"))
}

#[cfg(feature = "with-player")]
fn scheduled_duration(
    duration_map: &HashMap<u32, f64>,
    file_paths: &[String],
    schedule: &[(f64, Vec<Vec<String>>)],
) -> Option<f64> {
    schedule
        .iter()
        .flat_map(|(_, groups)| groups.iter().flatten())
        .filter_map(|source| source_duration(duration_map, file_paths, source))
        .max_by(f64::total_cmp)
}

#[cfg(feature = "with-player")]
fn source_duration(
    duration_map: &HashMap<u32, f64>,
    file_paths: &[String],
    source: &str,
) -> Option<f64> {
    let index = source.parse::<u32>().ok().or_else(|| {
        file_paths
            .iter()
            .position(|path| path == source)
            .map(|index| index as u32)
    })?;
    duration_map
        .get(&index)
        .copied()
        .filter(|duration| is_valid_duration(*duration))
}

#[cfg(feature = "with-player")]
fn longest_duration(duration_map: &HashMap<u32, f64>) -> Option<f64> {
    duration_map
        .values()
        .copied()
        .filter(|duration| is_valid_duration(*duration))
        .max_by(f64::total_cmp)
}

#[cfg(feature = "with-player")]
fn average_duration(duration_map: &HashMap<u32, f64>) -> Option<f64> {
    let mut durations = duration_map
        .values()
        .copied()
        .filter(|duration| is_valid_duration(*duration));
    let first = durations.next()?;
    let (shortest, longest) = durations.fold((first, first), |(shortest, longest), duration| {
        (shortest.min(duration), longest.max(duration))
    });
    Some((shortest + longest) / 2.0)
}

fn is_valid_duration(duration: f64) -> bool {
    duration.is_finite() && duration > 0.0
}

#[cfg(all(test, feature = "with-player"))]
mod tests {
    use std::collections::HashMap;

    use super::{average_duration, longest_duration, scheduled_duration};

    fn duration_map() -> HashMap<u32, f64> {
        HashMap::from([(1, 30.0), (2, 45.0), (3, 60.0)])
    }

    #[test]
    fn scheduled_duration_uses_every_selected_shuffle_source() {
        let schedule = vec![
            (0.0, vec![vec!["1".to_owned()], vec!["2".to_owned()]]),
            (12.0, vec![vec!["3".to_owned()]]),
        ];

        assert_eq!(
            scheduled_duration(&duration_map(), &[], &schedule),
            Some(60.0)
        );
    }

    #[test]
    fn uninitialized_container_duration_is_midpoint_of_possible_lengths() {
        assert_eq!(average_duration(&duration_map()), Some(45.0));
    }

    #[test]
    fn static_file_duration_uses_the_longest_audio_stream() {
        assert_eq!(longest_duration(&duration_map()), Some(60.0));
    }
}

fn preflight_supported_format(path: &Path) -> Result<(), PlaybackLoadError> {
    #[cfg(not(feature = "with-player"))]
    {
        let _ = path;
        return Ok(());
    }

    #[cfg(feature = "with-player")]
    {
        let path_string = path
            .to_str()
            .ok_or_else(|| PlaybackLoadError::other(anyhow!("path contains invalid UTF-8")))?;

        if check_audio_file_supported(path_string).supported {
            Ok(())
        } else {
            Err(PlaybackLoadError::UnsupportedFormat {
                file_name: display_file_name(path),
            })
        }
    }
}

#[cfg_attr(not(feature = "with-player"), allow(dead_code))]
fn display_file_name(path: &Path) -> String {
    path.file_name()
        .and_then(|name| name.to_str())
        .map(str::to_owned)
        .unwrap_or_else(|| path.display().to_string())
}

impl Drop for PlaybackController {
    fn drop(&mut self) {
        self.shutdown();
    }
}
