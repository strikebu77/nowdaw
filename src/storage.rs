use anyhow::{Context, Result, ensure};
use nowdaw_engine::{
    dsp::{Bounce, Graph},
    *,
};
use std::{
    fs::{self, File},
    io::{BufReader, BufWriter, Write},
    path::{Path, PathBuf},
};
use tempfile::NamedTempFile;

pub fn load(path: &Path) -> Result<Project> {
    read_project(BufReader::new(File::open(path)?))
        .with_context(|| format!("opening {}", path.display()))
}
pub fn read_media(path: &Path) -> Result<Vec<u8>> {
    let meta = path.metadata()?;
    ensure!(
        meta.is_file() && meta.len() <= 800_000_000,
        "expected a media file smaller than 800 MB"
    );
    Ok(fs::read(path)?)
}
pub fn atomic(
    path: &Path,
    overwrite: bool,
    write: impl FnOnce(&mut BufWriter<&mut File>) -> Result<()>,
) -> Result<()> {
    let parent = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    let mut temp = NamedTempFile::new_in(parent)?;
    {
        let mut writer = BufWriter::new(temp.as_file_mut());
        write(&mut writer)?;
        writer.flush()?;
    }
    temp.as_file().sync_all()?;
    if overwrite {
        temp.persist(path)?;
    } else {
        temp.persist_noclobber(path)?;
    }
    #[cfg(unix)]
    if let Ok(dir) = File::open(parent) {
        let _ = dir.sync_all();
    }
    Ok(())
}
pub fn save(path: &Path, p: &Project, overwrite: bool) -> Result<()> {
    atomic(path, overwrite, |writer| write_project(p, writer))
}
pub fn bounce(
    path: &Path,
    graph: &mut Graph,
    settings: Bounce,
    gain_db: f64,
    overwrite: bool,
    progress: impl FnMut(f32) -> bool,
) -> Result<()> {
    atomic(path, overwrite, |writer| {
        settings.write_gain(graph, writer, gain_db, progress)?;
        Ok(())
    })
}
pub fn data_path(name: &str) -> Option<PathBuf> {
    let d = directories::ProjectDirs::from("studio", "NowDAW", "NowDAW")?;
    fs::create_dir_all(d.data_local_dir()).ok()?;
    Some(d.data_local_dir().join(name))
}
