use crate::{
    driver::{Result, Session},
    sizes::Size,
    station::{digest, epoch},
};
use serde_json::{json, Value as V};
use std::{
    fs::{self, File},
    io::{BufWriter, Write},
    path::{Path, PathBuf},
};

pub struct Report {
    dir: PathBuf,
    shots: String,
    log: BufWriter<File>,
    summary: V,
    records: Vec<V>,
    issues: usize,
    pub expected: usize,
}
impl Report {
    pub fn peer_files(&self, engine: &str, k: &Size) -> Result<PathBuf> {
        let root = self.dir.join("peer-files");
        if !root.exists() {
            fs::create_dir(&root)?;
        }
        if root.canonicalize()?.parent() != Some(self.dir.canonicalize()?.as_path()) {
            return Err("進度檔位置不合".into());
        }
        let folder = root.join(format!("{engine}-{}", k.label));
        fs::create_dir(&folder)?;
        Ok(folder)
    }
    pub fn progress_event(&mut self, v: V) -> Result<()> {
        let mut f = fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(self.dir.join("steps.jsonl"))?;
        serde_json::to_writer(&mut f, &v)?;
        f.write_all(b"\n")?;
        Ok(())
    }
    pub fn new(out: &Path, shots: &str, plan: V) -> Result<Self> {
        if out.exists() {
            return Err("請指定未使用過的新資料夾".into());
        }
        if let Some(parent) = out.parent() {
            fs::create_dir_all(parent)?;
        }
        fs::create_dir(out)?;
        fs::create_dir(out.join("screens"))?;
        let log = BufWriter::new(File::create(out.join("measurements.jsonl"))?);
        let mut s = Self {
            dir: out.to_owned(),
            shots: shots.into(),
            log,
            summary: json!({"plan":plan,"startedEpochMs":epoch(),"sessions":[],"captures":[],"errors":[],"version":null,"driver":"Playwright 1.62.1 via stdio","runner":"Rust","input":"synthetic","protocol":"localhost only"}),
            records: vec![],
            issues: 0,
            expected: 0,
        };
        if s.summary["plan"]["mode"] == "gallery" {
            s.summary["protocol"] = json!("file root only");
            s.summary["input"] = json!("static-local-gallery");
        }
        s.progress()?;
        Ok(s)
    }
    pub fn version(&mut self, version: &str) -> Result<()> {
        if !self.summary["version"].is_null() && self.summary["version"] != version {
            return Err("測試中途版本不一致".into());
        }
        self.summary["version"] = json!(version);
        Ok(())
    }
    pub fn trace(&mut self, v: V) {
        if v["denied"] != 0 || v["pageErrors"] != json!([]) || v["requestFailures"] != json!([]) {
            self.issues += 1;
        }
        self.summary["sessions"].as_array_mut().unwrap().push(v);
    }
    pub fn shot(
        &mut self,
        s: &mut Session,
        k: &Size,
        label: &str,
        failed: bool,
        sample: bool,
    ) -> Result<V> {
        if self.shots == "none"
            || (!failed && self.shots != "all" && !(self.shots == "sample" && sample))
        {
            return Ok(V::Null);
        }
        let file = format!("screens/{}-{}-{label}.png", s.engine, k.label);
        let path = self.dir.join(&file);
        s.settle(90)?;
        s.shot(&path, k.width, k.height)?;
        let hash = digest(&path)?;
        self.summary["captures"].as_array_mut().unwrap().push(
            json!({"file":file,"width":k.width,"height":k.height,"engine":s.engine,"sha256":hash}),
        );
        Ok(json!(file))
    }
    pub fn push(&mut self, row: V) -> Result<()> {
        if row["problems"] != json!([]) {
            self.issues += 1;
        }
        serde_json::to_writer(&mut self.log, &row)?;
        self.log.write_all(b"\n")?;
        self.records.push(row);
        Ok(())
    }
    pub fn progress(&mut self) -> Result<()> {
        self.log.flush()?;
        self.summary["updatedEpochMs"] = json!(epoch());
        self.summary["checks"] = json!(self.records.len());
        self.summary["expected"] = json!(self.expected);
        self.summary["issues"] = json!(self.issues);
        self.summary["photos"] = json!(self.summary["captures"].as_array().unwrap().len());
        fs::write(
            self.dir.join(".summary.tmp"),
            serde_json::to_vec_pretty(&self.summary)?,
        )?;
        fs::rename(self.dir.join(".summary.tmp"), self.dir.join("summary.json"))?;
        Ok(())
    }
    pub fn finish(mut self, error: Option<String>) -> Result<()> {
        if let Some(msg) = error {
            self.issues += 1;
            self.summary["errors"]
                .as_array_mut()
                .unwrap()
                .push(json!(msg));
        }
        if self.records.len() != self.expected || self.expected == 0 {
            self.issues += 1;
            self.summary["errors"]
                .as_array_mut()
                .unwrap()
                .push(json!("未完成預定測試"))
        }
        self.summary["passed"] = json!(self.issues == 0);
        self.summary["finishedEpochMs"] = json!(epoch());
        self.progress()?;
        println!(
            "checks={} expected={} photos={} issues={}",
            self.records.len(),
            self.expected,
            self.summary["photos"],
            self.issues
        );
        let mut out = BufWriter::new(File::create(self.dir.join("results.json"))?);
        self.summary["results"] = V::Array(self.records);
        serde_json::to_writer(&mut out, &self.summary)?;
        out.flush()?;
        if self.issues > 0 {
            return Err(format!(
                "驗收有疑義，請查 summary.json 和 measurements.jsonl。{}",
                self.summary["errors"]
            )
            .into());
        }
        Ok(())
    }
}
