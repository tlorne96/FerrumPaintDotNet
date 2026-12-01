//! Private, verified native snapshots used only for an update/restart. Original files are never saved over.
use crate::{app::App, document::Document, fileio};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

#[derive(Serialize, Deserialize)]
struct Entry {
    snapshot: String,
    name: String,
    original_path: Option<PathBuf>,
    dirty: bool,
    zoom: f32,
    centre: [f32; 2],
    selection: Option<String>,
}
#[derive(Serialize, Deserialize)]
struct Session {
    schema: u32,
    current: usize,
    tool: String,
    primary: [u8; 4],
    secondary: [u8; 4],
    docs: Vec<Entry>,
}

pub fn save(app: &mut App, dir: &Path) -> Result<PathBuf, String> {
    app.commit_pending();
    let mut entries = Vec::new();
    for (i, doc) in app.docs.iter().enumerate() {
        let snapshot = format!("document-{i}.ferrum");
        let path = dir.join(&snapshot);
        fileio::save(doc, &path).map_err(|e| format!("Cannot back up {}: {e}", doc.name))?;
        let check = fileio::load(&path)?;
        if check.width != doc.width || check.height != doc.height || check.active != doc.active || check.layers.len() != doc.layers.len()
            || check.layers.iter().zip(&doc.layers).any(|(a,b)| a.name != b.name || a.visible != b.visible || a.opacity != b.opacity || a.blend != b.blend || a.pixmap.data() != b.pixmap.data()) {
            return Err(format!("Recovery verification failed for {}. Update cancelled; your document is still open.", doc.name));
        }
        let selection = if let Some(mask) = &doc.selection {
            let name = format!("selection-{i}.bin");
            std::fs::write(dir.join(&name), mask.data()).map_err(|e| e.to_string())?;
            Some(name)
        } else { None };
        entries.push(Entry { snapshot, name: doc.name.clone(), original_path: doc.path.clone(), dirty: doc.is_dirty(), zoom: doc.view.zoom, centre: [doc.view.center.x, doc.view.center.y], selection });
    }
    let c = |v: crate::raster::Col| [v.r, v.g, v.b, v.a];
    let session = Session { schema: 1, current: app.cur, tool: app.tool.name().into(), primary: c(app.primary), secondary: c(app.secondary), docs: entries };
    let path = dir.join("session.json");
    write_json(&path, &session)?;
    // Ensure the complete manifest and every recovery file can be read before allowing a restart.
    let (_, recovered) = load(&path)?;
    for (original, restored) in app.docs.iter().zip(&recovered) {
        if original.selection.as_ref().map(|s|s.data()) != restored.selection.as_ref().map(|s|s.data()) {
            return Err(format!("Selection recovery verification failed for {}. Update cancelled.",original.name));
        }
    }
    Ok(path)
}

pub fn write_json(path: &Path, data: &impl Serialize) -> Result<(), String> {
    use std::io::Write;
    let bytes = serde_json::to_vec_pretty(data).map_err(|e| e.to_string())?;
    let tmp = path.with_extension("json.part");
    let mut f = std::fs::OpenOptions::new().write(true).create_new(true).open(&tmp).map_err(|e| e.to_string())?;
    f.write_all(&bytes).map_err(|e| e.to_string())?;
    f.sync_all().map_err(|e| e.to_string())?;
    drop(f);
    std::fs::rename(tmp, path).map_err(|e| e.to_string())
}

fn private_file(dir: &Path, name: &str) -> Result<PathBuf, String> {
    if Path::new(name).components().count() != 1 || !matches!(Path::new(name).components().next(), Some(std::path::Component::Normal(_))) {
        return Err("Invalid recovery file name.".into());
    }
    Ok(dir.join(name))
}

fn load(path: &Path) -> Result<(Session, Vec<Document>), String> {
    let bytes = std::fs::read(path).map_err(|e| e.to_string())?;
    if bytes.len() > 2 * 1024 * 1024 { return Err("Recovery manifest is too large.".into()); }
    let s: Session = serde_json::from_slice(&bytes).map_err(|e| e.to_string())?;
    if s.schema != 1 || s.docs.len() > 1000 { return Err("Unsupported recovery manifest.".into()); }
    let dir = path.parent().ok_or("Missing recovery directory")?;
    let mut docs = Vec::new();
    for e in &s.docs {
        let mut d = fileio::load(&private_file(dir, &e.snapshot)?)?;
        d.name = e.name.clone();
        d.path = e.original_path.clone();
        d.saved_state = if e.dirty { u64::MAX } else { d.state_id() };
        if e.zoom.is_finite() && e.zoom > 0.0 && e.centre.iter().all(|x| x.is_finite()) {
            d.view.zoom = e.zoom.clamp(0.01, 32.0);
            d.view.center = egui::vec2(e.centre[0], e.centre[1]);
            d.view.needs_fit = false;
        }
        if let Some(name) = &e.selection {
            let data = std::fs::read(private_file(dir, name)?).map_err(|e| e.to_string())?;
            let mut mask = tiny_skia::Mask::new(d.width, d.height).ok_or("Cannot allocate recovered selection")?;
            if mask.data().len() != data.len() { return Err("Invalid recovered selection.".into()); }
            mask.data_mut().copy_from_slice(&data);
            d.set_selection(Some(mask));
        }
        docs.push(d);
    }
    Ok((s, docs))
}

pub fn restore(app: &mut App, path: &Path) -> Result<(), String> {
    let (session, docs) = load(path)?;
    app.docs = docs;
    app.cur = session.current.min(app.docs.len().saturating_sub(1));
    app.pending = crate::canvas::Pending::None;
    if let Some(&tool) = crate::tools::Tool::ALL.iter().find(|t| t.name() == session.tool) { app.tool = tool; }
    let c = |v: [u8; 4]| crate::raster::Col::rgba(v[0], v[1], v[2], v[3]);
    app.primary = c(session.primary);
    app.secondary = c(session.secondary);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn recovery_preserves_unsaved_layers_paths_and_selection() {
        let temp = tempfile::tempdir().unwrap();
        let mut a = App::with_files(vec![]);
        a.docs.clear();
        a.new_document(40, 30);
        a.docs[0].path = Some(temp.path().join("original.pdn"));
        a.docs[0].add_layer();
        a.docs[0].layers[1].name = "unsaved top layer".into();
        a.docs[0].layers[1].pixmap.fill(tiny_skia::Color::from_rgba8(10, 20, 30, 255));
        a.docs[0].set_selection(Some(crate::raster::full_mask(40,30)));
        let manifest = save(&mut a, temp.path()).unwrap();
        assert!(!temp.path().join("original.pdn").exists(), "original files must not be written");
        let mut b = App::with_files(vec![]);
        restore(&mut b, &manifest).unwrap();
        assert_eq!(b.docs.len(), 1);
        assert!(b.docs[0].is_dirty());
        assert_eq!(b.docs[0].layers[1].name, "unsaved top layer");
        assert_eq!(b.docs[0].layers[1].pixmap.data(), a.docs[0].layers[1].pixmap.data());
        assert_eq!(b.docs[0].path, a.docs[0].path);
        assert_eq!(b.docs[0].selection.as_ref().unwrap().data(), a.docs[0].selection.as_ref().unwrap().data());
    }
    #[test]
    fn recovery_preserves_multiple_documents_and_editing_state() {
        let temp = tempfile::tempdir().unwrap();
        let mut a = App::with_files(vec![]);
        a.docs.clear();
        a.new_document(40,30);
        a.docs[0].name = "clean document".into();
        a.docs[0].saved_state = a.docs[0].state_id();
        a.new_document(20,15);
        a.docs[1].name = "dirty document".into();
        a.docs[1].add_layer();
        a.docs[1].view.zoom = 2.5;
        a.docs[1].view.center = egui::vec2(7.0,8.0);
        a.cur = 1;
        a.tool = crate::tools::Tool::SmartClone;
        a.primary = crate::raster::Col::rgba(1,2,3,4);
        a.secondary = crate::raster::Col::rgba(5,6,7,8);
        let manifest = save(&mut a,temp.path()).unwrap();
        let mut b = App::with_files(vec![]);
        restore(&mut b,&manifest).unwrap();
        assert_eq!(b.docs.len(),2);
        assert_eq!(b.cur,1);
        assert!(!b.docs[0].is_dirty());
        assert!(b.docs[1].is_dirty());
        assert_eq!(b.docs[0].name,"clean document");
        assert_eq!(b.docs[1].name,"dirty document");
        assert_eq!(b.docs[1].active,a.docs[1].active);
        assert_eq!(b.docs[1].view.zoom,2.5);
        assert_eq!(b.docs[1].view.center,egui::vec2(7.0,8.0));
        assert_eq!(b.tool,a.tool);
        assert_eq!(b.primary,a.primary);
        assert_eq!(b.secondary,a.secondary);
    }
    #[test]
    fn recovery_refuses_path_traversal() {
        let d = Path::new("recovery");
        assert!(private_file(d, "../original.pdn").is_err());
        assert!(private_file(d, "/tmp/file").is_err());
        assert!(private_file(d, "document-0.ferrum").is_ok());
    }
}
