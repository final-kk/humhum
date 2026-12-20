use std::{fs, path::PathBuf};

pub fn isolated(root: PathBuf) -> PathBuf {
    fs::create_dir_all(&root).unwrap();
    let file = root.join("paths.json");
    let mut paths = if file.exists() {
        serde_json::from_slice::<humhum_schema::ResourcePaths>(&fs::read(&file).unwrap()).unwrap()
    } else {
        humhum_schema::ResourcePaths {
            include_default_vst3_paths: false,
            ..Default::default()
        }
    };
    paths.project_directory = Some(root.join("test-projects").display().to_string());
    fs::write(file, serde_json::to_vec(&paths).unwrap()).unwrap();
    root
}
