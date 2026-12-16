//! disk-cleanup: find and reclaim disk space.

use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::time::{Duration, SystemTime};

use clap::{Args, Parser, Subcommand};
use disk_cleanup::{
    Config, Excludes, History, IfMissing, ScanReport, SystemTrash, default_config_path,
    default_history_path, plan, render_dry_run, render_human, render_json, render_outcome,
    scan_all, trash_candidates, unreadable_note,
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
        #[command(flatten)]
        roots: RootArgs,
        /// Print candidates as JSON.
        #[arg(long)]
        json: bool,
    },
    /// Move the build artifacts of dormant projects to the Trash. Without
    /// --trash, only lists them and changes nothing.
    Clean {
        #[command(flatten)]
        roots: RootArgs,
        /// Move the listed candidates to the Trash. Nothing is ever deleted
        /// permanently: empty the Trash to free the space.
        #[arg(long)]
        trash: bool,
        /// Don't open the picker; list (or with --trash, trash) the build
        /// artifacts of dormant projects.
        #[arg(long)]
        no_picker: bool,
    },
}

#[derive(Args)]
struct RootArgs {
    /// Folder to scan instead of the config's roots (or your home folder),
    /// for this run only. Repeat it to scan several.
    #[arg(long = "root", value_name = "PATH")]
    scan_roots: Vec<PathBuf>,
}

fn main() -> ExitCode {
    let cli = Cli::parse();
    run(cli).unwrap_or_else(|message| {
        eprintln!("disk-cleanup: {message}");
        ExitCode::FAILURE
    })
}

/// What every command needs: the home folder, the config, and the excludes.
struct Setup {
    home: PathBuf,
    config_file: PathBuf,
    config: Config,
    excludes: Excludes,
}

fn run(cli: Cli) -> Result<ExitCode, String> {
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
    let setup = Setup {
        home,
        config_file,
        config,
        excludes,
    };

    match cli.command {
        Command::Scan { roots, json } => {
            let report = scan(&setup, roots)?;
            if json {
                println!("{}", render_json(&report));
            } else {
                print!("{}", render_human(&report));
            }
            print_unreadable_note(&report);
            Ok(ExitCode::SUCCESS)
        }
        Command::Clean {
            roots,
            trash,
            no_picker: _,
        } => run_clean(&setup, roots, trash),
    }
}

/// `clean`: a dry run, or with `trash` set, moves the pre-tickable candidates
/// to the Trash and records them in the history.
fn run_clean(setup: &Setup, roots: RootArgs, trash: bool) -> Result<ExitCode, String> {
    let report = scan(setup, roots)?;
    let unreadable = report.unreadable;
    let days = setup.config.dormant_days;
    let cutoff = SystemTime::now()
        .checked_sub(Duration::from_hours(days.saturating_mul(24)))
        .unwrap_or(SystemTime::UNIX_EPOCH);
    let plan = plan(report, &setup.excludes, cutoff);
    let exit = if trash {
        let data_home = std::env::var_os("XDG_DATA_HOME");
        let trasher = SystemTrash::new(&setup.home, data_home.as_deref());
        let state_home = std::env::var_os("XDG_STATE_HOME");
        let history = History::new(default_history_path(&setup.home, state_home.as_deref()));
        let outcome = trash_candidates(plan.to_trash, &trasher, &history);
        print!("{}", render_outcome(&outcome));
        if outcome.had_errors() {
            ExitCode::FAILURE
        } else {
            ExitCode::SUCCESS
        }
    } else {
        print!("{}", render_dry_run(&plan, days));
        ExitCode::SUCCESS
    };
    if let Some(note) = unreadable_note(unreadable) {
        eprintln!("{note}");
    }
    Ok(exit)
}

/// Scans the chosen roots. `--root` wins over the config's roots, which win
/// over the home folder.
fn scan(setup: &Setup, roots: RootArgs) -> Result<ScanReport, String> {
    let (scan_roots, from_config) = match (roots.scan_roots, &setup.config.scan_roots) {
        (flags, _) if !flags.is_empty() => (flags, false),
        (_, Some(configured)) => (configured.clone(), true),
        _ => (vec![setup.home.clone()], false),
    };
    let scan_roots = scan_roots
        .iter()
        .map(|r| {
            check_scan_root(r, &setup.excludes).map_err(|why| {
                if from_config {
                    format!(
                        "invalid config file {}: in `roots`: {why}",
                        setup.config_file.display()
                    )
                } else {
                    why
                }
            })
        })
        .collect::<Result<Vec<_>, _>>()?;
    Ok(scan_all(&scan_roots, &setup.excludes))
}

/// The unreadable note goes on stderr, so `--json` output stays valid JSON.
fn print_unreadable_note(report: &ScanReport) {
    if let Some(note) = unreadable_note(report.unreadable) {
        eprintln!("{note}");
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
