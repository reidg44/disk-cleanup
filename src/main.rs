//! disk-cleanup: find and reclaim disk space.

use std::path::PathBuf;
use std::process::ExitCode;

use clap::{Parser, Subcommand};
use disk_cleanup::{Excludes, render_human, render_json, scan, unreadable_note};

/// Find and reclaim disk space from caches, build artifacts, and other clutter.
#[derive(Parser)]
#[command(version, about)]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// List clutter and its reclaimable size. Changes nothing on disk.
    Scan {
        /// Folder to scan instead of your home folder, for this run only.
        #[arg(long = "root", value_name = "PATH")]
        scan_root: Option<PathBuf>,
        /// Print candidates as JSON.
        #[arg(long)]
        json: bool,
    },
}

fn main() -> ExitCode {
    let cli = Cli::parse();
    match cli.command {
        Command::Scan { scan_root, json } => run_scan(scan_root, json),
    }
}

fn run_scan(scan_root: Option<PathBuf>, json: bool) -> ExitCode {
    let Some(home) = std::env::home_dir() else {
        eprintln!("disk-cleanup: can't find your home folder; set HOME");
        return ExitCode::FAILURE;
    };
    // Resolve symlinks so excludes and candidate paths compare like for like.
    let home = home.canonicalize().unwrap_or(home);
    let mut excludes = Excludes::builtin(&home);
    if let Some(data_home) = std::env::var_os("XDG_DATA_HOME").filter(|v| !v.is_empty()) {
        let trash = PathBuf::from(data_home).join("Trash");
        excludes.add(trash.canonicalize().unwrap_or(trash));
    }

    let scan_root = scan_root.unwrap_or_else(|| home.clone());
    let scan_root = match scan_root.canonicalize() {
        Ok(r) if r.is_dir() => r,
        Ok(r) => {
            eprintln!("disk-cleanup: {} is not a folder", r.display());
            return ExitCode::FAILURE;
        }
        Err(e) => {
            eprintln!("disk-cleanup: can't open {}: {e}", scan_root.display());
            return ExitCode::FAILURE;
        }
    };
    if excludes.covers(&scan_root) {
        eprintln!(
            "disk-cleanup: {} is inside an exclude (such as ~/Library, the Trash, or a cloud-sync folder), so it is never scanned",
            scan_root.display()
        );
        return ExitCode::FAILURE;
    }

    let report = scan(&scan_root, &excludes);
    if json {
        println!("{}", render_json(&report));
    } else {
        print!("{}", render_human(&report));
    }
    // On stderr, so `--json` output stays valid JSON.
    if let Some(note) = unreadable_note(report.unreadable) {
        eprintln!("{note}");
    }
    ExitCode::SUCCESS
}
