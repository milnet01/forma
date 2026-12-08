use sculta_core::render::{render_camera_png_bytes, Camera};
use sculta_core::{Scene, SceneError};
use std::fs;
use std::path::Path;

pub fn render(scene: &Scene, all: bool, path: &Path, png: &Path) -> Result<(), SceneError> {
    let camera: Camera = serde_json::from_slice(
        &fs::read(path)
            .map_err(|e| SceneError::OpFailed(format!("read {}: {e}", path.display())))?,
    )
    .map_err(|e| SceneError::OpFailed(format!("camera {}: {e}", path.display())))?;
    let mesh = if all {
        scene.merged_scene_mesh()?
    } else {
        scene.merged_mesh(None)?
    };
    let image = render_camera_png_bytes(&mesh, &camera).map_err(SceneError::OpFailed)?;
    fs::write(png, image).map_err(|e| SceneError::OpFailed(format!("write {}: {e}", png.display())))
}
