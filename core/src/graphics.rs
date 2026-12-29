use crate::mark;
use std::collections::BTreeMap;
use std::fs;
use std::io;
use std::path::Path;

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use crate::int_enum;

int_enum!(GraphicsApi { Default, Direct3D11, Vulkan, OpenGL });

/// Графіка клієнта. Значення -1 і false означають «лишити як у Roblox».
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase", default)]
pub struct GraphicsOptions {
    /// 1–21
    pub quality: i32,
    /// 0–3
    pub textures: i32,
    /// 1, 2, 4
    pub smoothing: i32,
    pub no_grass: bool,
    pub simple_shapes: bool,
    pub pause_light: bool,
    pub gray_sky: bool,
    pub api: GraphicsApi,
}

impl Default for GraphicsOptions {
    fn default() -> Self {
        Self { quality: -1, textures: -1, smoothing: -1, no_grass: false, simple_shapes: false, pause_light: false, gray_sky: false, api: GraphicsApi::Default }
    }
}

impl GraphicsOptions {
    pub fn ready() -> [(&'static str, Self); 3] {
        [
            (mark!("Roblox default"), Self::default()),
            (mark!("Economical"), Self { quality: 5, textures: 1, smoothing: 1, no_grass: true, ..Self::default() }),
            (mark!("Lowest"), Self { quality: 1, textures: 0, smoothing: 1, no_grass: true, simple_shapes: true, pause_light: true, gray_sky: true, ..Self::default() }),
        ]
    }

    pub fn flags(&self) -> BTreeMap<&'static str, String> {
        let mut f = BTreeMap::new();
        if self.quality > 0 {
            f.insert("DFIntDebugFRMQualityLevelOverride", self.quality.to_string());
        }
        if self.textures >= 0 {
            f.insert("DFFlagTextureQualityOverrideEnabled", "True".into());
            f.insert("DFIntTextureQualityOverride", self.textures.to_string());
        }
        if self.smoothing > 0 {
            f.insert("FIntDebugForceMSAASamples", self.smoothing.to_string());
        }
        let on = |set: bool, keys: &[&'static str], value: &str, f: &mut BTreeMap<&'static str, String>| {
            if set {
                f.extend(keys.iter().map(|k| (*k, value.to_owned())));
            }
        };
        on(self.no_grass, &["FIntFRMMinGrassDistance", "FIntFRMMaxGrassDistance"], "0", &mut f);
        on(self.simple_shapes, &SHAPES, "0", &mut f);
        on(self.pause_light, &["DFFlagDebugPauseVoxelizer"], "True", &mut f);
        on(self.gray_sky, &["FFlagDebugSkyGray"], "True", &mut f);
        if self.api != GraphicsApi::Default {
            f.insert(APIS[self.api.index() - 1], "True".into());
        }
        f
    }

    /// Записує графіку в теку клієнта. Файл, який не вдалося розібрати, лишається як був.
    /// Повертає true, якщо файл змінився.
    pub fn write(&self, client_folder: &Path) -> io::Result<bool> {
        let folder = client_folder.join("ClientSettings");
        let file = folder.join("ClientAppSettings.json");
        let before = match fs::read_to_string(&file) {
            Ok(text) => Some(text),
            Err(e) if e.kind() == io::ErrorKind::NotFound => None,
            Err(e) => return Err(e),
        };
        let mut all = match before.as_deref().map(|t| t.trim_start_matches('\u{feff}').trim()) {
            None | Some("") => Map::new(),
            Some(text) => match serde_json::from_str(text) {
                Ok(Value::Object(map)) => map,
                Ok(_) => Map::new(),
                Err(_) => return Ok(false),
            },
        };
        let old = all.clone();
        // Чужих ключів у файлі не чіпаємо.
        for key in Self::ours() {
            all.shift_remove(key);
        }
        all.extend(self.flags().into_iter().map(|(k, v)| (k.to_owned(), Value::String(v))));
        if all.is_empty() {
            return match before {
                Some(_) => fs::remove_file(&file).map(|()| true),
                None => Ok(false),
            };
        }
        if all == old {
            return Ok(false);
        }
        fs::create_dir_all(&folder)?;
        fs::write(&file, serde_json::to_vec_pretty(&all)?)?;
        Ok(true)
    }

    /// Усі ключі, які може записати ця програма.
    fn ours() -> impl Iterator<Item = &'static str> {
        Self::ready()[2].1.flags().into_keys().chain(APIS)
    }
}

const SHAPES: [&str; 4] = [
    "DFIntCSGLevelOfDetailSwitchingDistance",
    "DFIntCSGLevelOfDetailSwitchingDistanceL12",
    "DFIntCSGLevelOfDetailSwitchingDistanceL23",
    "DFIntCSGLevelOfDetailSwitchingDistanceL34",
];
const APIS: [&str; 3] = ["FFlagDebugGraphicsPreferD3D11", "FFlagDebugGraphicsPreferVulkan", "FFlagDebugGraphicsPreferOpenGL"];
