// SPDX-License-Identifier: MPL-2.0
//! Opt-in and privacy-redacted diagnostics for document operations.

/// Fixed presentation and export format categories.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Format {
    Pptx,
    Ppt,
    Ppsx,
    Potx,
    Pptm,
    Odp,
    Otp,
    Fodp,
    Markdown,
    Svg,
    Pdf,
    Png,
    Jpeg,
}

impl From<crate::DeckFormat> for Format {
    fn from(value: crate::DeckFormat) -> Self {
        match value {
            crate::DeckFormat::Pptx => Self::Pptx,
            crate::DeckFormat::Ppt => Self::Ppt,
            crate::DeckFormat::Ppsx => Self::Ppsx,
            crate::DeckFormat::Potx => Self::Potx,
            crate::DeckFormat::Pptm => Self::Pptm,
            crate::DeckFormat::Odp => Self::Odp,
            crate::DeckFormat::Otp => Self::Otp,
            crate::DeckFormat::Fodp => Self::Fodp,
            crate::DeckFormat::Markdown => Self::Markdown,
        }
    }
}

/// What of a clip needed another program, or another way than the usual one.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ClipStep {
    /// Its length and streams.
    Probe,
    Poster,
    Picture,
    Sound,
    /// A program that played it ended long before the clip.
    Stopped,
}

/// Only fixed categories go to disk. Never pass document contents, paths,
/// error strings or clipboard data to this sink.
#[derive(Debug)]
pub enum Event {
    NarrowText,
    Percent,
    NoOutline,
    PlaceholderGradient,
    PasteLine,
    TranslucentLine,
    DarkLine,
    AcceptLosses,
    TimingEdit {
        trees: usize,
        effects: usize,
        rebuilt: bool,
    },
    AnimationWarning {
        odp: bool,
        kept: bool,
        slides: usize,
    },
    /// How many slides of a file opened with all that is on them, as objects alone, and
    /// as pictures.
    SlidesHeld {
        whole: usize,
        objects: usize,
        pictures: usize,
    },
    /// How many objects an OpenDocument file has as they were, and how many are new.
    ObjectsKept {
        kept: usize,
        rewritten: usize,
    },
    /// Complex objects that somebody deleted and the save takes out of the file.
    ObjectsDeleted {
        kinds: usize,
    },
    /// No decoder for a part of a clip. The kind is one of the fixed names of formats.
    ClipFallback {
        kind: &'static str,
        step: ClipStep,
    },
    /// The groups, charts and other objects of designs that an OpenDocument file has
    /// whole, and those it only shows or leaves out.
    DesignObjects {
        whole: usize,
        lost: usize,
    },
    /// Whether the designs of an OpenDocument file came back whole. Else its slides show
    /// what the file has drawn of them.
    DesignsRestored {
        whole: bool,
    },
    /// Shapes that were joined or cut.
    ShapesMerged {
        operands: usize,
        curved: bool,
        regions: usize,
    },
    /// The names of kinds here and below are the fixed ones of the app, never the text,
    /// name or path of anything in a file.
    TransitionSet {
        transition_kind: &'static str,
        direction: u8,
        all: bool,
    },
    EffectsSet {
        /// The first one that is not as it was.
        effect_preset: &'static str,
        direction: u8,
        effects: usize,
    },
    DiagramEdit {
        diagram_layout: &'static str,
        node_count: usize,
        depth: usize,
        rtl: bool,
    },
    ChartEdit {
        chart_family: &'static str,
        series: usize,
        secondary_axis_series: usize,
        points: usize,
        combined: bool,
    },
    MasterObject {
        master_object_kind: &'static str,
        change: &'static str,
        objects: usize,
    },
    GradientFill {
        gradient_kind: &'static str,
        stops: usize,
        background: bool,
    },
    CropMask {
        crop_mask: &'static str,
        pictures: usize,
    },
    AudienceMonitor {
        monitor_count: usize,
        /// None: the slides stay in a window.
        selected_monitor_index: Option<usize>,
        /// The one that was chosen is not there.
        fallback: bool,
    },
    SaveError(std::io::ErrorKind),
    OpenFormat {
        format: Format,
        slides: usize,
    },
    SaveFormat {
        format: Format,
        slides: usize,
    },
    ExportFormat {
        format: Format,
        slides: usize,
    },
    RuntimeHealthCheck {
        debug_mode: bool,
        cli_runs: usize,
        cli_peak_kib: u64,
        ui_peak_kib: u64,
    },
}

#[cfg(not(target_arch = "wasm32"))]
pub const DEFAULT_LOG_MAX_BYTES: u64 = 256 * 1024;

/// Size-capped two-file rotating log writer (`shara2e7.log` and `shara2e7.log.1`)
/// storing only redacted diagnostic event categories.
#[cfg(not(target_arch = "wasm32"))]
pub struct RotatingLog {
    dir: std::path::PathBuf,
    max_bytes: u64,
}

#[cfg(not(target_arch = "wasm32"))]
impl RotatingLog {
    pub fn open(dir: &std::path::Path, max_bytes: u64) -> std::io::Result<Self> {
        std::fs::create_dir_all(dir)?;
        Ok(Self {
            dir: dir.to_path_buf(),
            max_bytes: max_bytes.max(64),
        })
    }

    pub fn active_path(&self) -> std::path::PathBuf {
        self.dir.join("shara2e7.log")
    }

    pub fn rotated_path(&self) -> std::path::PathBuf {
        self.dir.join("shara2e7.log.1")
    }

    pub fn record_event(&mut self, event: &Event) {
        use std::io::Write as _;
        let ts = chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Secs, true);
        let line = format!("{ts} {event:?}\n");
        let active = self.active_path();
        let current = std::fs::metadata(&active).map_or(0, |m| m.len());
        if current > 0 && current.saturating_add(line.len() as u64) > self.max_bytes {
            let rotated = self.rotated_path();
            let _ = std::fs::remove_file(&rotated);
            let _ = std::fs::rename(&active, rotated);
        }
        if let Ok(mut file) = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(active)
        {
            let _ = file.write_all(line.as_bytes());
        }
    }
}

#[cfg(not(target_arch = "wasm32"))]
static ROTATING_LOG: std::sync::LazyLock<std::sync::Mutex<Option<RotatingLog>>> =
    std::sync::LazyLock::new(|| std::sync::Mutex::new(None));

#[cfg(not(target_arch = "wasm32"))]
pub fn keep_logs_in(dir: Option<std::path::PathBuf>) {
    keep_logs_in_with_limit(dir, DEFAULT_LOG_MAX_BYTES);
}

#[cfg(not(target_arch = "wasm32"))]
pub fn keep_logs_in_with_limit(dir: Option<std::path::PathBuf>, max_bytes: u64) {
    if let Ok(mut slot) = ROTATING_LOG.lock() {
        *slot = dir.and_then(|path| RotatingLog::open(&path, max_bytes).ok());
    }
}

impl Event {
    pub fn record(self) {
        match self {
            Self::TimingEdit {
                trees,
                effects,
                rebuilt,
            } => {
                tracing::info!(trees, effects, rebuilt, "PowerPoint timing edit");
            }
            Self::AnimationWarning { odp, kept, slides } => {
                tracing::warn!(odp, kept, slides, "animation loss before save");
            }
            Self::SlidesHeld {
                whole,
                objects,
                pictures,
            } => {
                tracing::info!(whole, objects, pictures, "slides opened for editing");
            }
            Self::ObjectsKept { kept, rewritten } => {
                tracing::info!(kept, rewritten, "OpenDocument objects saved");
            }
            Self::ObjectsDeleted { kinds } => {
                tracing::warn!(kinds, "deleted objects before save");
            }
            Self::ClipFallback { kind, step } => {
                tracing::warn!(kind, ?step, "no local decoder for the clip");
            }
            Self::DesignObjects { whole, lost: 0 } => {
                tracing::info!(whole, "OpenDocument design objects");
            }
            Self::DesignObjects { whole, lost } => {
                tracing::warn!(whole, lost, "OpenDocument design objects not whole");
            }
            Self::DesignsRestored { whole: true } => {
                tracing::info!("OpenDocument designs restored");
            }
            Self::DesignsRestored { whole: false } => {
                tracing::warn!("OpenDocument designs shown as they are drawn");
            }
            Self::ShapesMerged {
                operands,
                curved,
                regions,
            } => {
                tracing::info!(operands, curved, regions, "shapes combined");
            }
            Self::TransitionSet {
                transition_kind,
                direction,
                all,
            } => {
                tracing::info!(transition_kind, direction, all, "slide transition");
            }
            Self::EffectsSet {
                effect_preset,
                direction,
                effects,
            } => {
                tracing::info!(effect_preset, direction, effects, "slide animations");
            }
            Self::DiagramEdit {
                diagram_layout,
                node_count,
                depth,
                rtl,
            } => {
                tracing::info!(diagram_layout, node_count, depth, rtl, "diagram laid out");
            }
            Self::ChartEdit {
                chart_family,
                series,
                secondary_axis_series,
                points,
                combined,
            } => {
                tracing::info!(
                    chart_family,
                    series,
                    secondary_axis_series,
                    points,
                    combined,
                    "chart edited"
                );
            }
            Self::MasterObject {
                master_object_kind,
                change,
                objects,
            } => {
                tracing::info!(master_object_kind, change, objects, "design objects edited");
            }
            Self::GradientFill {
                gradient_kind,
                stops,
                background,
            } => {
                tracing::info!(gradient_kind, stops, background, "gradient fill");
            }
            Self::CropMask {
                crop_mask,
                pictures,
            } => {
                tracing::info!(crop_mask, pictures, "picture shape");
            }
            Self::AudienceMonitor {
                monitor_count,
                selected_monitor_index,
                fallback,
            } => {
                tracing::info!(
                    monitor_count,
                    selected_monitor_index,
                    fallback,
                    "audience monitor"
                );
            }
            Self::OpenFormat { format, slides } => {
                let span = tracing::info_span!(
                    "presentation_format",
                    op = "open",
                    format = ?format,
                    slides
                );
                let _guard = span.enter();
                tracing::info!(op = "open", format = ?format, slides, "format operation");
            }
            Self::SaveFormat { format, slides } => {
                let span = tracing::info_span!(
                    "presentation_format",
                    op = "save",
                    format = ?format,
                    slides
                );
                let _guard = span.enter();
                tracing::info!(op = "save", format = ?format, slides, "format operation");
            }
            Self::ExportFormat { format, slides } => {
                let span = tracing::info_span!(
                    "presentation_format",
                    op = "export",
                    format = ?format,
                    slides
                );
                let _guard = span.enter();
                tracing::info!(op = "export", format = ?format, slides, "format operation");
            }
            Self::RuntimeHealthCheck {
                debug_mode,
                cli_runs,
                cli_peak_kib,
                ui_peak_kib,
            } => {
                let span = tracing::info_span!(
                    "runtime_health_check",
                    debug_mode,
                    cli_runs,
                    cli_peak_kib,
                    ui_peak_kib
                );
                let _guard = span.enter();
                tracing::info!(
                    debug_mode,
                    cli_runs,
                    cli_peak_kib,
                    ui_peak_kib,
                    "runtime crash and memory health check"
                );
            }
            _ => {
                tracing::trace!(event = ?self, "presentation operation");
            }
        }
        #[cfg(not(target_arch = "wasm32"))]
        {
            use std::{
                fs::File,
                sync::{LazyLock, Mutex},
            };
            // A new file per diagnostic run. Never truncate or append to an
            // existing file. A logging failure must not interrupt a save.
            static LOG: LazyLock<Option<Mutex<(File, usize)>>> = LazyLock::new(|| {
                let path = std::env::var_os("SHARA2E7_TRACE_FILE")?;
                Some(Mutex::new((File::create_new(path).ok()?, 4096)))
            });
            if let Some(log) = LOG.as_ref()
                && let Ok(mut state) = log.lock()
            {
                let (file, left) = &mut *state;
                self.write(file, left);
            }
            if let Ok(mut slot) = ROTATING_LOG.lock()
                && let Some(logger) = slot.as_mut()
            {
                logger.record_event(&self);
            }
        }
    }

    #[cfg(any(test, not(target_arch = "wasm32")))]
    fn write(&self, out: &mut impl std::io::Write, left: &mut usize) {
        if *left > 0 {
            *left -= 1;
            let _ = writeln!(out, "{self:?}");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn diagnostics_only_write_categories_and_stop_at_the_limit() {
        let mut out = Vec::new();
        let mut left = 2;
        let error =
            std::io::Error::new(std::io::ErrorKind::StorageFull, "private-folder/title.pptx");
        for event in [
            Event::NarrowText,
            Event::SaveError(error.kind()),
            Event::PasteLine,
        ] {
            event.write(&mut out, &mut left);
        }
        assert_eq!(out.as_slice(), b"NarrowText\nSaveError(StorageFull)\n");
    }
}
