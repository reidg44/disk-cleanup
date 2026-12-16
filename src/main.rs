//! disk-cleanup: find and reclaim disk space.

use std::path::{Path, PathBuf};
use std::process::ExitCode;

use clap::{Parser, Subcommand};
use disk_cleanup::{
    Config, Excludes, IfMissing, default_config_path, render_human, render_json, scan_all,
    unreadable_note,
};

/// Find and reclaim disk space from caches, build artifacts, and other clutter.
#[derive(Parser)]
#[command(version, about)]
struct Cli {
    /// Config file to read instead of ~/.config/disk-cleanup/config.toml.
    #[arg(long, value_name = "PATH", global = true)]
    config: Option<PathBuf>,
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// List clutter and its reclaimable size. Changes nothing on disk.
    Scan {
        /// Folder to scan instead of the config's roots (or your home folder),
        /// for this run only. Repeat it to scan several.
        #[arg(long = "root", value_name = "PATH")]
        scan_roots: Vec<PathBuf>,
        /// Print candidates as JSON.
        #[arg(long)]
        json: bool,
    },
}

fn main() -> ExitCode {
    let cli = Cli::parse();
    match run(cli) {
        Ok(()) => ExitCode::SUCCESS,
        Err(message) => {
            eprintln!("disk-cleanup: {message}");
            ExitCode::FAILURE
        }
    }
}

fn run(cli: Cli) -> Result<(), String> {
    let home = std::env::home_dir().ok_or("can't find your home folder; set HOME")?;
    // Resolve symlinks so excludes and candidate paths compare like for like.
    let home = home.canonicalize().unwrap_or(home);

    let config_file = cli.config.clone().unwrap_or_else(|| {
        default_config_path(&home, std::env::var_os("XDG_CONFIG_HOME").as_deref())
    });
    let if_missing = if cli.config.is_some() {
        IfMissing::Fail
    } else {
        IfMissing::UseDefaults
    };
    let config = Config::load(&config_file, &home, if_missing).map_err(|e| e.to_string())?;
    let excludes = excludes(&home, &config);

    match cli.command {
        Command::Scan { scan_roots, json } => {
            // `--root` wins over the config's roots, which win over home.
            let (scan_roots, from_config) = match (scan_roots, config.scan_roots) {
                (flags, _) if !flags.is_empty() => (flags, false),
                (_, Some(configured)) => (configured, true),
                _ => (vec![home.clone()], false),
            };
            let scan_roots = scan_roots
                .iter()
                .map(|r| {
                    check_scan_root(r, &excludes).map_err(|why| {
                        if from_config {
                            format!(
                                "invalid config file {}: in `roots`: {why}",
                                config_file.display()
                            )
                        } else {
                            why
                        }
                    })
                })
                .collect::<Result<Vec<_>, _>>()?;
            run_scan(&scan_roots, &excludes, json);
            Ok(())
        }
    }
}

/// The built-in excludes, the XDG Trash, and the config's excludes.
fn excludes(home: &Path, config: &Config) -> Excludes {
    let mut excludes = Excludes::builtin(home);
    let xdg_trash = std::env::var_os("XDG_DATA_HOME")
        .filter(|v| !v.is_empty())
        .map(|data_home| PathBuf::from(data_home).join("Trash"));
    for path in xdg_trash.into_iter().chain(config.excludes.iter().cloned()) {
        excludes.add(path.canonicalize().unwrap_or(path));
    }
    excludes
}

/// Canonicalizes a scan root and checks it is a folder outside every exclude.
fn check_scan_root(scan_root: &Path, excludes: &Excludes) -> Result<PathBuf, String> {
    let root = scan_root
        .canonicalize()
        .map_err(|e| format!("can't open {}: {e}", scan_root.display()))?;
    if !root.is_dir() {
        return Err(format!("{} is not a folder", root.display()));
    }
    if excludes.covers(&root) {
        return Err(format!(
            "{} is inside an exclude (such as ~/Library, the Trash, or a cloud-sync folder), so it is never scanned",
            root.display()
        ));
    }
    Ok(root)
}

fn run_scan(scan_roots: &[PathBuf], excludes: &Excludes, json: bool) {
    let report = scan_all(scan_roots, excludes);
    if json {
        println!("{}", render_json(&report));
    } else {
        print!("{}", render_human(&report));
    }
    // On stderr, so `--json` output stays valid JSON.
    if let Some(note) = unreadable_note(report.unreadable) {
        eprintln!("{note}");
    }
}
