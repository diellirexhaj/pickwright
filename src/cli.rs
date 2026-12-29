//! `pickwright-check`: the same measurements without a window, for scripts and agents.

use anyhow::{Result, bail};
use std::path::PathBuf;
use std::sync::Mutex;

use crate::engine;
use crate::store::{Store, data_dir};

pub const HELP: &str = "\
pickwright-check: measures photos and says what each one needs

  pickwright-check <folder or photo> [options]

  --deep         also look into subfolders
  --json         everything as JSON
  --csv          a table for a spreadsheet
  --best <n>     only the best n photos that do not all show the same
  --page <file>  a page on which a client chooses, as one .html file
  --fresh        measure again instead of using saved results
  --help         this text
";

pub fn run(args: Vec<String>) -> Result<()> {
    let (mut deep, mut json, mut csv, mut fresh) = (false, false, false, false);
    let (mut best, mut page, mut folder) = (None, None, None);
    let mut args = args.into_iter();
    while let Some(a) = args.next() {
        match a.as_str() {
            "--deep" => deep = true,
            "--json" => json = true,
            "--csv" => csv = true,
            "--fresh" => fresh = true,
            "--best" => match args.next().and_then(|n| n.parse::<usize>().ok()) {
                Some(n) => best = Some(n),
                None => bail!("--best needs a number"),
            },
            "--page" => match args.next() {
                Some(f) if !f.starts_with("--") => page = Some(PathBuf::from(f)),
                _ => bail!("--page needs a file name"),
            },
            "--help" | "-h" => {
                print!("{HELP}");
                return Ok(());
            }
            a if a.starts_with("--") => bail!("unknown option {a}\n\n{HELP}"),
            _ => folder = Some(PathBuf::from(a)),
        }
    }
    let Some(folder) = folder else { bail!("which folder?\n\n{HELP}") };
    let store = if fresh { Store::in_memory()? } else { Store::open(&data_dir())? };
    let mut photos = engine::scan(&folder, deep, &store)?;
    if photos.is_empty() {
        bail!("no photos in {}", folder.display());
    }
    // As many at once as the window uses: each photo needs a few hundred megabytes for a moment.
    let threads = std::thread::available_parallelism().map_or(4, |n| n.get()).div_ceil(2);
    let queue = Mutex::new(photos.iter_mut());
    // A function of its own, so that the lock is free again before the measuring starts.
    let next = || queue.lock().ok().and_then(|mut q| q.next());
    std::thread::scope(|s| {
        for _ in 0..threads {
            s.spawn(|| {
                while let Some(p) = next() {
                    match engine::measure(&p.path, &p.key, &p.exif, &store) {
                        Ok(a) => p.analysis = Some(a.into()),
                        Err(e) => p.error = Some(format!("{e:#}")),
                    }
                }
            });
        }
    });
    engine::compare(&mut photos);
    if let Some(n) = best {
        let known: Vec<usize> = (0..photos.len()).filter(|i| photos[*i].analysis.is_some()).collect();
        let all: Vec<_> = known.iter().filter_map(|i| engine::candidate(&photos[*i])).collect();
        let keep: Vec<usize> = crate::pick::best_set(&all, n).into_iter().map(|i| known[i]).collect();
        let mut i = 0;
        photos.retain(|_| {
            i += 1;
            keep.contains(&(i - 1))
        });
    }
    if let Some(page) = page {
        if page.exists() {
            bail!("{} exists already", page.display());
        }
        let items: Vec<_> = photos.iter().map(crate::export::Item::of).collect();
        let name = folder.canonicalize()?.file_name().map(|n| n.to_string_lossy().into_owned());
        let r = crate::export::gallery(
            &items,
            &name.unwrap_or_else(|| "Photos".into()),
            &page,
            &Default::default(),
        )?;
        r.errors.iter().for_each(|e| eprintln!("{e}"));
        println!("{} photos in {}", r.done, page.display());
    } else if csv {
        print!("{}", crate::export::csv(photos.iter()));
    } else if json {
        let list: Vec<_> = photos
            .iter()
            .map(|p| {
                let mut a = serde_json::to_value(p.analysis.as_deref()).unwrap_or_default();
                // Long number tables that only the window needs.
                if let Some(a) = a.as_object_mut() {
                    a.remove("print");
                    a.get_mut("tone").and_then(|t| t.as_object_mut()).map(|t| t.remove("hist"));
                    a.get_mut("blur").and_then(|t| t.as_object_mut()).map(|t| t.remove("map"));
                }
                serde_json::json!({
                    "file": p.path, "raw": p.raw, "camera": p.exif, "marks": p.marks, "group": p.group,
                    "best_of_group": p.winner, "error": p.error, "report": p.report,
                    "verdict": p.report.as_ref().map(|r| r.verdict()), "measured": a,
                })
            })
            .collect();
        println!("{}", serde_json::to_string_pretty(&list)?);
    } else {
        for p in &photos {
            let Some(r) = &p.report else {
                println!("  ?  {}  {}", p.name, p.error.as_deref().unwrap_or("not measured"));
                continue;
            };
            let group = p.group.map_or(String::new(), |g| {
                format!("  [group {}{}]", g + 1, if p.winner { ", best" } else { "" })
            });
            println!("{:>3}  {}  {}{group}", r.score.round(), p.name, r.verdict());
            for f in &r.findings {
                println!("       {}: {}", f.kind.label(), f.what);
                println!("         -> {}", f.fix);
            }
        }
    }
    Ok(())
}
