use crate::{
    imaging::{self, Slots},
    settings::{Settings, Tool},
};
use anyhow::{Result, ensure};
use std::{
    cmp::Ordering,
    collections::HashMap,
    fs,
    path::{Path, PathBuf},
};

#[derive(Clone, Debug)]
pub struct Asset {
    pub path: PathBuf,
    pub from_folder: bool,
}

pub fn natural_cmp(a: &str, b: &str) -> Ordering {
    let (a, b) = (a.to_lowercase(), b.to_lowercase());
    let (mut a, mut b) = (a.as_str(), b.as_str());
    while !a.is_empty() && !b.is_empty() {
        if a.as_bytes()[0].is_ascii_digit() && b.as_bytes()[0].is_ascii_digit() {
            let digits = |s: &str| s.bytes().take_while(u8::is_ascii_digit).count();
            let (n, m) = (digits(a), digits(b));
            let (s, t) = (
                a[..n].trim_start_matches('0'),
                b[..m].trim_start_matches('0'),
            );
            let ord = s.len().cmp(&t.len()).then(s.cmp(t));
            if ord != Ordering::Equal {
                return ord;
            }
            a = &a[n..];
            b = &b[m..];
        } else {
            let (x, y) = (a.chars().next().unwrap(), b.chars().next().unwrap());
            if x != y {
                return x.cmp(&y);
            }
            a = &a[x.len_utf8()..];
            b = &b[y.len_utf8()..];
        }
    }
    a.cmp(b)
}

fn eligible(p: &Path, tool: Tool) -> bool {
    let name = imaging::stem(p).to_lowercase();
    let base = name
        .rsplit_once('_')
        .filter(|(_, n)| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
        .map_or(name.as_str(), |(base, _)| base);
    match tool {
        Tool::Pack => imaging::channel(p).is_some(),
        Tool::Split => !base
            .rsplit_once('_')
            .is_some_and(|(_, c)| matches!(c, "r" | "g" | "b" | "a")),
        Tool::Flip => {
            !(base.ends_with("_flipg")
                && p.extension().is_some_and(|s| s.eq_ignore_ascii_case("png")))
        }
        Tool::Stitch => true,
    }
}

pub fn collect(input: Vec<PathBuf>, tool: Tool) -> (Vec<Asset>, Vec<String>) {
    let mut assets = Vec::<Asset>::new();
    let mut seen = HashMap::new();
    let mut errors = vec![];
    let mut add = |path: PathBuf, from_folder: bool| {
        let key = path.to_string_lossy().to_lowercase();
        let i = *seen.entry(key).or_insert(assets.len());
        if i == assets.len() {
            assets.push(Asset { path, from_folder })
        } else if !from_folder {
            assets[i].from_folder = false;
        }
    };
    for p in input {
        if p.is_dir() {
            match fs::read_dir(&p) {
                Ok(dir) => {
                    let mut paths = vec![];
                    for entry in dir {
                        match entry {
                            Ok(e) => {
                                let file = e.path();
                                if imaging::supported(&file)
                                    && eligible(&file, tool)
                                    && file.is_file()
                                {
                                    paths.push(file);
                                }
                            }
                            Err(e) => errors.push(format!("{} · {e}", p.display())),
                        }
                    }
                    paths.sort_by(|a, b| natural_cmp(&a.to_string_lossy(), &b.to_string_lossy()));
                    for path in paths {
                        add(path, true);
                    }
                }
                Err(e) => errors.push(format!("{} · {e}", p.display())),
            }
        } else if imaging::supported(&p) && p.is_file() {
            add(p, false)
        } else {
            errors.push(format!("{} · 文件不存在或格式不支持", p.display()))
        }
    }
    (assets, errors)
}

#[derive(Clone, Default)]
pub struct Manual {
    pub slots: Slots,
    pub sources: [usize; 4],
    pub destination: Option<PathBuf>,
}

pub struct Job {
    pub opts: Settings,
    pub assets: Vec<Asset>,
    pub bands: [bool; 4],
    pub manual: Option<Manual>,
}

#[derive(Default)]
pub struct Report {
    pub outputs: Vec<PathBuf>,
    pub errors: Vec<String>,
}

impl Job {
    fn groups(&self) -> Vec<Vec<&Asset>> {
        let mut groups: Vec<Vec<&Asset>> = vec![];
        let mut ids = HashMap::new();
        for a in &self.assets {
            let p = &a.path;
            let key = match self.opts.mode() {
                Tool::Stitch if a.from_folder => p.parent().unwrap_or(Path::new("")).to_owned(),
                Tool::Stitch => PathBuf::new(),
                Tool::Pack => {
                    let Some((name, _)) = imaging::channel(p) else {
                        continue;
                    };
                    p.with_file_name(name.to_lowercase())
                }
                _ => p.clone(),
            };
            let i = *ids.entry(key).or_insert(groups.len());
            if i == groups.len() {
                groups.push(vec![]);
            }
            groups[i].push(a);
        }
        groups
    }

    fn process(&self, group: &[&Asset], report: &mut Report) -> Result<()> {
        let p = &group[0].path;
        match self.opts.mode() {
            Tool::Stitch => {
                let paths = group.iter().map(|a| a.path.as_path()).collect::<Vec<_>>();
                let output = imaging::stitch(&paths, &self.opts)?;
                report.outputs.push(output);
                if self.opts.delete_originals {
                    for path in paths {
                        if let Err(e) = fs::remove_file(path) {
                            report
                                .errors
                                .push(format!("无法删除 {} · {e}", path.display()))
                        }
                    }
                }
            }
            Tool::Split => {
                report
                    .outputs
                    .extend(imaging::split(p, self.bands, self.opts.split_png)?)
            }
            Tool::Flip => {
                report
                    .outputs
                    .extend(imaging::flip(p, &self.opts, group[0].from_folder)?)
            }
            Tool::Pack => {
                let mut slots = Slots::default();
                for a in group {
                    let (_, i) = imaging::channel(&a.path).unwrap();
                    ensure!(
                        slots[i].is_none(),
                        "{} 通道有多个文件，请手动选择",
                        imaging::LETTERS[i]
                    );
                    slots[i] = Some(a.path.clone());
                }
                report.outputs.push(imaging::pack(&slots, [0; 4], None)?)
            }
        }
        Ok(())
    }

    pub fn run(self, progress: impl Fn(usize, usize)) -> Report {
        let mut report = Report::default();
        if let Some(manual) = self.manual {
            match imaging::pack(&manual.slots, manual.sources, manual.destination.as_deref()) {
                Ok(p) => report.outputs.push(p),
                Err(e) => report.errors.push(format!("{e:#}")),
            }
            return report;
        }
        let groups = self.groups();
        for (i, group) in groups.iter().enumerate() {
            if let Err(e) = self.process(group, &mut report) {
                report
                    .errors
                    .push(format!("{} · {e:#}", group[0].path.display()));
            }
            progress(i + 1, groups.len());
        }
        report
    }
}
