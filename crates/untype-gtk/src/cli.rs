use clap::Parser;
use std::path::PathBuf;

#[derive(Parser, Debug, Clone, Default)]
#[command(name = "untype", about = "Untype - Native GNOME offline speech-to-text")]
pub struct CliArgs {
    /// Start with the main window hidden in the background
    #[arg(long)]
    pub start_hidden: bool,

    /// Mark launch as desktop login autostart (honors the "Start hidden at login" setting)
    #[arg(long)]
    pub autostart: bool,

    /// Disable the system tray icon
    #[arg(long)]
    pub no_tray: bool,

    /// Toggle dictation on/off (forwards to running instance over D-Bus)
    #[arg(long)]
    pub toggle_transcription: bool,

    /// Toggle dictation with LLM post-processing on/off
    #[arg(long)]
    pub toggle_post_process: bool,

    /// Cancel the active recording or transcription
    #[arg(long)]
    pub cancel: bool,

    /// Show the main window
    #[arg(long)]
    pub show: bool,

    /// Enable verbose debug mode
    #[arg(long)]
    pub debug: bool,

    /// Transcribe a WAV/audio file headlessly and print the transcript
    #[arg(short = 'f', long, value_name = "FILE")]
    pub transcribe_file: Option<PathBuf>,

    /// Model ID to use with --transcribe-file
    #[arg(long)]
    pub model: Option<String>,

    /// List available models and exit
    #[arg(long)]
    pub list_models: bool,

    /// List transcribe-cpp compute devices and exit
    #[arg(long)]
    pub list_devices: bool,

    /// Emit machine-readable JSON for --list-models / --transcribe-file
    #[arg(long)]
    pub json: bool,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_toggle_and_file_cli_flags() {
        let a = CliArgs::parse_from(["untype", "--toggle-transcription", "--start-hidden"]);
        assert!(a.toggle_transcription);
        assert!(a.start_hidden);
        assert!(!a.toggle_post_process);

        let b = CliArgs::parse_from(["untype", "-f", "/tmp/note.wav", "--model", "parakeet", "--json"]);
        assert_eq!(b.transcribe_file, Some(PathBuf::from("/tmp/note.wav")));
        assert_eq!(b.model.as_deref(), Some("parakeet"));
        assert!(b.json);
        let c = CliArgs::parse_from(["untype", "--autostart"]);
        assert!(c.autostart);
        assert!(!c.start_hidden);
    }
}
