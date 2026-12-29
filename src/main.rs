//! disk-cleanup: find and reclaim disk space.

use std::io::IsTerminal as _;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::atomic::AtomicBool;
use std::time::{Duration, SystemTime};

use clap::{Args, Parser, Subcommand};
use disk_cleanup::{
    Candidate, Config, DockerItem, Excludes, History, HistoryEntry, IfMissing, Os,
    PERMISSION_NOTICE, Picker, RunningProcesses, ScanRecord, ScanRecords, ScanReport,
    SinceLastScan, StopOnCtrlC, SystemTrash, TerminalProgress, Untrashable, Which, add_exclude,
    app_cache_root, app_caches_in, default_config_path, default_history_path, default_scans_path,
    docker_yes_items, find_app_caches, find_tool_caches, find_unopened_downloads, find_untrashable,
    free_after_trash_line, free_space_line, grower_lines, hidden_note, hide_small_app_caches,
    home_trash_items, known_tool_caches, list_docker_items, list_local_snapshots, notice_marker,
    notice_once, offer_access, open_full_disk_access, plan, prune_docker, reads_protected,
    render_denied, render_dry_run, render_human, render_json, render_outcome, render_pruned,
    render_restore, render_untrashable, render_would_prune, restorable, restore, scan_all,
    since_last_scan_line, trash_candidates, unreadable_note, with_progress,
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
    /// Pick clutter to move to the Trash. In a terminal this opens the
    /// picker; otherwise it lists what --trash would move (build artifacts of
    /// dormant projects, tool caches not in use) and changes nothing.
    Clean {
        #[command(flatten)]
        roots: RootArgs,
        /// Skip the picker and move the build artifacts of dormant projects
        /// and the tool caches not in use to the Trash. Nothing is ever
        /// deleted permanently: empty the Trash to free the space.
        #[arg(long)]
        trash: bool,
        /// Don't open the picker; only list what --trash would move.
        #[arg(long)]
        no_picker: bool,
        /// Skip the picker and prune Docker: delete all of its unused build
        /// cache and dangling images (never containers, tagged images, or
        /// volumes). Unlike trashing, this is for good. Use the picker to
        /// choose which ones, or to delete a separate builder's cache. Add --trash to trash candidates too.
        #[arg(long)]
        yes: bool,
    },
    /// Put candidates a `clean` moved to the Trash back where they were.
    /// With no paths, puts back everything the last `clean` trashed. Never
    /// replaces anything that is at a path now.
    Restore {
        /// Original paths to put back, as `clean` listed them.
        #[arg(value_name = "PATH", conflicts_with = "all")]
        paths: Vec<PathBuf>,
        /// Put back everything the history lists that is still in the Trash.
        #[arg(long)]
        all: bool,
        /// Only list what would be put back.
        #[arg(long)]
        dry_run: bool,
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
            let scan_roots = scan_roots(&setup, &roots)?;
            let report = scan(&setup, &scan_roots, !json);
            let since = remember_scan(&setup, &scan_roots, &report);
            if json {
                println!(
                    "{}",
                    render_json(
                        &report,
                        free_space(&setup.home),
                        &untrashable(&setup.home),
                        since.as_ref()
                    )
                );
                print_unreadable_note(&report);
            } else {
                print_human(&report, &setup.home, since.as_ref());
                let offer = if interactive() {
                    Offer::AndPrintRescan
                } else {
                    Offer::ListOnly
                };
                ask_for_access(&setup, &scan_roots, &report, offer)?;
            }
            Ok(ExitCode::SUCCESS)
        }
        Command::Clean {
            roots,
            trash,
            no_picker,
            yes,
        } => {
            // ADR 0001: the picker's confirm is consent; without a terminal
            // there is no picker, so only --trash trashes, and only --yes
            // prunes Docker (ADR 0004).
            let mode = if trash {
                Mode::Trash
            } else if !no_picker && !yes && interactive() {
                Mode::Picker
            } else {
                Mode::DryRun
            };
            run_clean(&setup, &roots, mode, yes)
        }
        Command::Restore {
            paths,
            all,
            dry_run,
        } => run_restore(&setup, paths, all, dry_run),
    }
}

/// `restore`: puts back what the history says `clean` trashed.
fn run_restore(
    setup: &Setup,
    paths: Vec<PathBuf>,
    all: bool,
    dry_run: bool,
) -> Result<ExitCode, String> {
    let which = if all {
        Which::All
    } else if paths.is_empty() {
        Which::LastRun
    } else {
        let cwd = std::env::current_dir().map_err(|e| e.to_string())?;
        Which::Paths(paths.into_iter().map(|p| cwd.join(p)).collect())
    };
    let history = history(setup);
    let entries = history
        .entries()
        .map_err(|e| format!("can't read {}: {e}", history.file().display()))?;
    let data_home = std::env::var_os("XDG_DATA_HOME");
    let trash_items = home_trash_items(&setup.home, data_home.as_deref());
    // In a terminal, a bare `restore` lets the user pick; piped, it puts
    // back the last run.
    if which == Which::LastRun && !dry_run && interactive() {
        return pick_and_restore(&entries, &trash_items, &setup.home);
    }
    let outcome = restore(&entries, &which, &trash_items, dry_run);
    print!("{}", render_restore(&outcome, dry_run));
    Ok(if outcome.had_errors() {
        ExitCode::FAILURE
    } else {
        ExitCode::SUCCESS
    })
}

/// Opens the restore picker over what the history lists and puts back what
/// the user confirms, by rename only and never onto anything. Anything but a
/// yes restores nothing.
fn pick_and_restore(
    entries: &[HistoryEntry],
    trash_items: &Path,
    home: &Path,
) -> Result<ExitCode, String> {
    let (items, unreadable) = restorable(entries, trash_items);
    if let Some(why) = unreadable {
        eprintln!(
            "Couldn't look in the Trash ({why}), so older candidates aren't listed. On macOS, give your terminal Full Disk Access and run restore again."
        );
    }
    let picker = Picker::for_restore(items).with_home(home.to_path_buf());
    if picker.is_empty() {
        println!("Nothing to restore.");
        return Ok(ExitCode::SUCCESS);
    }
    // `x` (exclude) is only for `clean`'s picker.
    let no_exclude = |_: &Path| Err("restore can't exclude".to_owned());
    let Some(chosen) = disk_cleanup::tui::run(picker, &no_exclude).map_err(|e| e.to_string())?
    else {
        println!("Nothing was restored.");
        return Ok(ExitCode::SUCCESS);
    };
    let paths = chosen.candidates.into_iter().map(|c| c.path).collect();
    let outcome = restore(entries, &Which::Paths(paths), trash_items, false);
    print!("{}", render_restore(&outcome, false));
    Ok(if outcome.had_errors() {
        ExitCode::FAILURE
    } else {
        ExitCode::SUCCESS
    })
}

/// The history file under the home folder (or `$XDG_STATE_HOME`).
fn history(setup: &Setup) -> History {
    let state_home = std::env::var_os("XDG_STATE_HOME");
    History::new(default_history_path(&setup.home, state_home.as_deref()))
}

/// How a `clean` run decides what to trash.
#[derive(Clone, Copy)]
enum Mode {
    /// The user picks in the picker and confirms (ADR 0001).
    Picker,
    /// `--trash`: trash the pre-tickable candidates without asking.
    Trash,
    /// List the pre-tickable candidates; change nothing.
    DryRun,
}

/// `clean` in the given mode. Outside the picker, `prune` (`--yes`) prunes
/// Docker; without it, the run only lists what a prune would delete.
fn run_clean(setup: &Setup, roots: &RootArgs, mode: Mode, prune: bool) -> Result<ExitCode, String> {
    let scan_roots = scan_roots(setup, roots)?;
    let mut report = scan(setup, &scan_roots, true);
    // Recorded before anything is trashed; `clean` shows no comparison.
    remember_scan(setup, &scan_roots, &report);
    // Before the picker, so a rescan after granting Full Disk Access feeds
    // it. Only the picker asks; a dry run and --trash just list.
    let offer = if matches!(mode, Mode::Picker) {
        Offer::AndRescanQuietly
    } else {
        Offer::ListOnly
    };
    if let Some(again) = ask_for_access(setup, &scan_roots, &report, offer)? {
        report = again;
    }
    let unreadable = report.unreadable;
    let hidden = hidden_note(&report);
    let days = setup.config.dormant_days;
    let plan = plan(report, &setup.excludes, days_ago(days));
    // `docker system df` only reads.
    let docker = list_docker_items();
    if let Err(why) = docker {
        eprintln!("{}", why.note());
    }
    let exit = match mode {
        Mode::Picker => {
            print_note(hidden.as_deref());
            let picker = Picker::new(plan)
                .with_home(setup.home.clone())
                .with_docker(docker);
            pick_and_trash(setup, picker)?
        }
        Mode::Trash => {
            let trashed = trash_and_report(setup, plan.to_trash);
            first_failure(trashed, prune_or_list(setup, docker.as_deref().ok(), prune))
        }
        Mode::DryRun => {
            print!("{}", render_dry_run(&plan, days, &setup.home));
            print_note(hidden.as_deref());
            let pruned = prune_or_list(setup, docker.as_deref().ok(), prune);
            print_free_space(&setup.home);
            pruned
        }
    };
    if let Some(note) = unreadable_note(unreadable) {
        eprintln!("{note}");
    }
    Ok(exit)
}

/// Opens the picker and trashes what the user confirms. Anything but a yes
/// trashes nothing.
fn pick_and_trash(setup: &Setup, picker: Picker) -> Result<ExitCode, String> {
    if picker.is_empty() {
        println!("No candidates found. Nothing was changed.");
        return Ok(ExitCode::SUCCESS);
    }
    // The full-screen picker restores the terminal before it returns, so
    // trashing prints its report as usual.
    let exclude =
        |path: &Path| add_exclude(&setup.config_file, &setup.home, path).map_err(|e| e.to_string());
    let chosen = disk_cleanup::tui::run(picker, &exclude).map_err(|e| e.to_string())?;
    let Some(choice) = chosen else {
        println!("Nothing was trashed.");
        return Ok(ExitCode::SUCCESS);
    };
    let trashed = if choice.candidates.is_empty() {
        ExitCode::SUCCESS
    } else {
        trash_and_report(setup, choice.candidates)
    };
    let pruned = if choice.docker_items.is_empty() {
        ExitCode::SUCCESS
    } else {
        prune_and_report(setup, &choice.docker_items)
    };
    Ok(first_failure(trashed, pruned))
}

/// Outside the picker: with `prune` (`--yes`), deletes all of Docker's
/// `items` but the ones in separate builders; without it, or with nothing to
/// delete, lists them and changes nothing. `None` is Docker not running.
fn prune_or_list(setup: &Setup, items: Option<&[DockerItem]>, prune: bool) -> ExitCode {
    let Some(items) = items else {
        return ExitCode::SUCCESS;
    };
    let yes_items = docker_yes_items(items);
    if prune && !yes_items.is_empty() {
        return prune_and_report(setup, &yes_items);
    }
    print!("{}", render_would_prune(items));
    ExitCode::SUCCESS
}

/// Deletes these Docker items, records the prune in the
/// history, and prints what it freed. The one thing the tool frees for good
/// (ADR 0004), and only after explicit consent: the picker's confirm or
/// `--yes`. When a prune fails partway, what it freed first still counts.
fn prune_and_report(setup: &Setup, items: &[DockerItem]) -> ExitCode {
    let pruned = prune_docker(items);
    let mut exit = ExitCode::SUCCESS;
    if pruned.failed.is_none() || pruned.freed > 0 {
        print!("{}", render_pruned(&pruned));
        let history = history(setup);
        if let Err(e) = history.record_docker_prune(pruned.freed, SystemTime::now()) {
            eprintln!(
                "disk-cleanup: couldn't record the prune in {}: {e}",
                history.file().display()
            );
            exit = ExitCode::FAILURE;
        }
    }
    if let Some(why) = pruned.failed {
        eprintln!("disk-cleanup: couldn't prune Docker: {why}");
        exit = ExitCode::FAILURE;
    }
    exit
}

/// `a` if it failed, otherwise `b`: the first failure of two steps.
fn first_failure(a: ExitCode, b: ExitCode) -> ExitCode {
    if a == ExitCode::SUCCESS { b } else { a }
}

/// Moves `candidates` to the Trash, records them in the history, and prints
/// the outcome. The one trashing path for both the picker and `--trash`.
/// Ctrl-C stops it after the candidate in progress, with a non-zero exit.
fn trash_and_report(setup: &Setup, candidates: Vec<Candidate>) -> ExitCode {
    let data_home = std::env::var_os("XDG_DATA_HOME");
    let trasher = SystemTrash::new(&setup.home, data_home.as_deref());
    let history = history(setup);
    // A fresh look at the processes: an owner may have started since the scan.
    let owners = RunningProcesses::snapshot();
    // Ctrl-C from here on finishes the candidate in progress, then stops.
    let ctrl_c = StopOnCtrlC::install()
        .inspect_err(|e| eprintln!("Ctrl-C will stop at once, mid-candidate ({e})."))
        .ok();
    let never = AtomicBool::new(false);
    let stop = ctrl_c.as_ref().map_or(&never, StopOnCtrlC::flag);
    let outcome = trash_candidates(candidates, &trasher, &history, &owners, stop);
    drop(ctrl_c);
    print!("{}", render_outcome(&outcome));
    if let Some(free) = free_space(&setup.home) {
        println!(
            "{}",
            free_after_trash_line(free, outcome.trashed_reclaimable_size())
        );
    }
    if !outcome.trashed.is_empty() {
        println!("Changed your mind? `disk-cleanup restore` puts them back.");
    }
    if outcome.had_errors() || outcome.stopped {
        ExitCode::FAILURE
    } else {
        ExitCode::SUCCESS
    }
}

/// Records `report`, a scan of `scan_roots`, in the scan records, and
/// returns how it differs from the last scan of the same roots (`None` when
/// there was none). A file that can't be read or written never fails the
/// scan: a failed write prints one warning on stderr.
fn remember_scan(
    setup: &Setup,
    scan_roots: &[PathBuf],
    report: &ScanReport,
) -> Option<SinceLastScan> {
    let state_home = std::env::var_os("XDG_STATE_HOME");
    let records = ScanRecords::new(default_scans_path(&setup.home, state_home.as_deref()));
    let now = SystemTime::now();
    let record = ScanRecord::new(report, scan_roots, now);
    let earlier = records.latest_for(scan_roots).ok().flatten();
    if let Err(e) = records.record(&record, now) {
        eprintln!(
            "disk-cleanup: couldn't record this scan in {}: {e}",
            records.file().display()
        );
    }
    earlier.map(|earlier| SinceLastScan::between(&earlier, &record))
}

/// The scan roots: `--root` wins over the config's roots, which win over the
/// home folder. Each is canonicalized and checked by [`check_scan_root`].
fn scan_roots(setup: &Setup, roots: &RootArgs) -> Result<Vec<PathBuf>, String> {
    let (scan_roots, from_config) = match (&roots.scan_roots, &setup.config.scan_roots) {
        (flags, _) if !flags.is_empty() => (flags.clone(), false),
        (_, Some(configured)) => (configured.clone(), true),
        _ => (vec![setup.home.clone()], false),
    };
    scan_roots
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
        .collect()
}

/// Scans the chosen roots for build artifacts and large files, `~/Downloads`
/// for unopened downloads, the known locations (plus the config's) for tool
/// caches, and the system's cache location (plus the config's) for app
/// caches. The scan roots (see [`scan_roots`]) don't change where caches or
/// downloads are.
///
/// With `show_progress`, and stderr a terminal, a progress line on stderr
/// shows what the scan is reading; it is cleared before this returns.
fn scan(setup: &Setup, scan_roots: &[PathBuf], show_progress: bool) -> ScanReport {
    // Before the first read of Desktop, Documents, or Downloads, say why
    // macOS may ask for permission (once per machine).
    if Os::current() == Os::MacOs && reads_protected(&setup.home, scan_roots, &setup.excludes) {
        let state_home = std::env::var_os("XDG_STATE_HOME");
        let marker = notice_marker(&setup.home, state_home.as_deref());
        // Only a terminal counts as shown: a piped or scripted run's stderr
        // may never be read, so it leaves the marker alone.
        if !std::io::stderr().is_terminal() {
            if !marker.exists() {
                eprintln!("{PERMISSION_NOTICE}");
            }
        } else if let Some(notice) = notice_once(&marker) {
            eprintln!("{notice}");
        }
    }
    let find = || find_all(setup, scan_roots);
    if show_progress && std::io::stderr().is_terminal() {
        with_progress(Box::new(TerminalProgress::new(&setup.home)), find)
    } else {
        find()
    }
}

/// Every candidate under `scan_roots`, in `~/Downloads`, and in the tool
/// caches and app caches: the scan itself, after [`scan`]'s checks.
fn find_all(setup: &Setup, scan_roots: &[PathBuf]) -> ScanReport {
    let config = &setup.config;
    let mut report = scan_all(scan_roots, &setup.excludes, Some(config.large_file_min));
    let downloads = setup.home.join("Downloads");
    let downloads = downloads.canonicalize().unwrap_or(downloads);
    report.merge(find_unopened_downloads(
        &downloads,
        &setup.excludes,
        config.stale_download_min,
        days_ago(config.stale_download_days),
    ));
    let env = |name: &str| std::env::var_os(name);
    let mut caches = known_tool_caches(&setup.home, Os::current(), &env);
    caches.extend(setup.config.tool_caches.iter().cloned());
    // Only the config's excludes apply: the built-in ones (~/Library) hold
    // known tool caches and app caches on macOS.
    let config_excludes: Vec<PathBuf> = setup
        .config
        .excludes
        .iter()
        .map(|e| e.canonicalize().unwrap_or_else(|_| e.clone()))
        .collect();
    let running = RunningProcesses::snapshot();
    let tool_caches = find_tool_caches(&caches, &config_excludes, &running);
    // App caches skip every tool cache location, found or not: one the tool
    // cache pass couldn't read is already counted as unreadable.
    let tool_cache_locations: Vec<PathBuf> = caches.iter().map(|c| c.path.clone()).collect();
    // The config's app caches come first, so their owner wins over the one
    // a folder name points to.
    let mut app_locations = setup.config.app_caches.clone();
    let (found, skipped_root) = app_caches_in(
        &app_cache_root(&setup.home, Os::current(), &env),
        Os::current(),
    );
    app_locations.extend(found);
    let mut app_caches = find_app_caches(
        &app_locations,
        &config_excludes,
        &tool_cache_locations,
        &running,
    );
    app_caches.merge(skipped_root);
    let mut cache_folders = folders(&tool_caches);
    cache_folders.extend(folders(&app_caches));
    // Hide small app caches only now, so what they hold is still dropped
    // from the other candidates.
    let config_app_caches: Vec<PathBuf> =
        config.app_caches.iter().map(|c| c.path.clone()).collect();
    hide_small_app_caches(&mut app_caches, config.app_cache_min, &config_app_caches);
    report.drop_inside_caches(&cache_folders);
    report.merge(tool_caches);
    report.merge(app_caches);
    report
}

/// The paths of `report`'s candidates.
fn folders(report: &ScanReport) -> Vec<PathBuf> {
    report.candidates.iter().map(|c| c.path.clone()).collect()
}

/// The time `days` days ago (the epoch, if that's before it).
fn days_ago(days: u64) -> SystemTime {
    SystemTime::now()
        .checked_sub(Duration::from_hours(days.saturating_mul(24)))
        .unwrap_or(SystemTime::UNIX_EPOCH)
}

/// Prints `note` on stdout, if there is one.
fn print_note(note: Option<&str>) {
    if let Some(note) = note {
        println!("{note}");
    }
}

/// The space the user can still write on the disk holding `home`, or `None`
/// when it can't be read.
fn free_space(home: &Path) -> Option<u64> {
    fs4::available_space(home).ok()
}

/// The home disk's free space line on stdout, when it can be read.
fn print_free_space(home: &Path) {
    if let Some(free) = free_space(home) {
        println!("{}", free_space_line(free));
    }
}

/// Untrashable space (macOS only): Docker Desktop's disk image under `home`
/// and the APFS local snapshots. Only `scan` reads it; `clean` never does,
/// so none of it can reach the picker or the Trash.
fn untrashable(home: &Path) -> Vec<Untrashable> {
    if Os::current() != Os::MacOs {
        return Vec::new();
    }
    find_untrashable(home, list_local_snapshots().as_deref())
}

/// `scan`'s candidates, what changed since the last scan (when given), its
/// untrashable space, and the home disk's free space on stdout, then the
/// unreadable note on stderr.
fn print_human(report: &ScanReport, home: &Path, since: Option<&SinceLastScan>) {
    print!("{}", render_human(report, home));
    if let Some(since) = since {
        println!("{}", since_last_scan_line(since, SystemTime::now()));
        print!("{}", grower_lines(since, home));
    }
    if let Some(section) = render_untrashable(&untrashable(home)) {
        print!("{section}");
    }
    print_free_space(home);
    print_unreadable_note(report);
}

/// Whether stdin and stdout are both a terminal, so the user can answer.
fn interactive() -> bool {
    std::io::stdin().is_terminal() && std::io::stdout().is_terminal()
}

/// What [`ask_for_access`] does after listing the denied folders.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Offer {
    /// Nothing more: no terminal, a dry run, or `--trash`.
    ListOnly,
    /// Offer Full Disk Access and a rescan, and print the rescan's results
    /// (`scan`).
    AndPrintRescan,
    /// Offer Full Disk Access and a rescan, and hand the rescan back
    /// without printing it (`clean`, whose picker shows it).
    AndRescanQuietly,
}

/// macOS only: lists the denied folders in `report`, then makes `offer`.
/// Returns the rescanned report, if a rescan ran.
fn ask_for_access(
    setup: &Setup,
    scan_roots: &[PathBuf],
    report: &ScanReport,
    offer: Offer,
) -> Result<Option<ScanReport>, String> {
    if Os::current() != Os::MacOs {
        return Ok(None);
    }
    let Some(list) = render_denied(&report.denied) else {
        return Ok(None);
    };
    print!("{list}");
    if offer == Offer::ListOnly {
        return Ok(None);
    }
    let mut rescanned = None;
    let mut rescan = || {
        let again = scan(setup, scan_roots, true);
        if offer == Offer::AndPrintRescan {
            print_human(&again, &setup.home, None);
        }
        let denied = again.denied.clone();
        rescanned = Some(again);
        denied
    };
    offer_access(
        &mut std::io::stdin().lock(),
        &mut std::io::stdout(),
        &mut open_full_disk_access,
        &mut rescan,
    )
    .map_err(|e| e.to_string())?;
    Ok(rescanned)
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
