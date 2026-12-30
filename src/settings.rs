use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use std::{
    fs,
    path::{Path, PathBuf},
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(usize)]
pub enum Tool {
    Stitch,
    Split,
    Flip,
    Pack,
}

impl Tool {
    pub const ORDER: [Self; 4] = [Self::Stitch, Self::Split, Self::Pack, Self::Flip];
    pub fn title(self) -> &'static str {
        match self {
            Self::Stitch => "拼接图片",
            Self::Split => "分离通道",
            Self::Pack => "合并通道",
            Self::Flip => "反转 G 通道",
        }
    }
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub tool: usize,
    pub pinned: bool,
    pub instant: bool,
    pub show_list: bool,
    pub compact_width: u32,
    pub compact_height: u32,
    pub name: String,
    pub names: Vec<String>,
    pub format: String,
    pub date: bool,
    pub index: bool,
    pub subfolder: bool,
    pub open_folder: bool,
    pub delete_originals: bool,
    pub flip_suffix: bool,
    pub flip_folder: bool,
    pub split_png: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            tool: 0,
            pinned: false,
            instant: true,
            show_list: false,
            compact_width: 400,
            compact_height: 246,
            name: "New".into(),
            names: vec!["New".into()],
            format: "JPG".into(),
            date: true,
            index: true,
            subfolder: true,
            open_folder: true,
            delete_originals: false,
            flip_suffix: true,
            flip_folder: false,
            split_png: false,
        }
    }
}

impl Settings {
    pub fn mode(&self) -> Tool {
        Tool::ORDER
            .into_iter()
            .find(|t| *t as usize == self.tool)
            .unwrap_or(Tool::Stitch)
    }

    pub fn load(dir: &Path) -> Self {
        for file in ["LS图像小工具-Rust.json", "LS图像小工具.json"] {
            if let Ok(data) = fs::read(dir.join(file))
                && let Ok(mut options) = serde_json::from_slice::<Self>(&data)
            {
                options.tool = options.mode() as usize;
                if options.format != "PNG" {
                    options.format = "JPG".into();
                }
                options.compact_width = options.compact_width.clamp(390, 1600);
                options.compact_height = options.compact_height.clamp(246, 1000);
                return options;
            }
        }
        Self::default()
    }

    pub fn save(&self, dir: &Path) -> Result<()> {
        fs::create_dir_all(dir)?;
        let mut tmp = tempfile::NamedTempFile::new_in(dir)?;
        serde_json::to_writer_pretty(tmp.as_file_mut(), self)?;
        tmp.persist(dir.join("LS图像小工具-Rust.json"))
            .context("无法保存设置")?;
        Ok(())
    }
}

pub fn directory() -> PathBuf {
    dirs::document_dir()
        .or_else(dirs::config_dir)
        .unwrap_or_else(|| PathBuf::from("."))
        .join("LS_Toolkit")
}
