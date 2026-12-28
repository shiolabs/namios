//! Modules shared by Settings (nami-gui) and nami-desktop.
//! nami-desktop includes these files with `#[path]`; nami-gui re-exports them at its root.

#[allow(dead_code)]
pub mod pods;
#[allow(dead_code)]
pub mod pods_art;
pub mod wifi;
pub mod pairing;
pub mod sound;
#[allow(dead_code)]
pub mod shortcuts;
#[allow(dead_code)]
pub mod battery;
pub mod screen_light;
pub mod control_modules;
pub mod widget_faces;
pub mod widget_layout;
pub mod wall;
#[allow(dead_code)]
pub mod plugin_files;
pub mod plugin_box;
#[allow(dead_code)]
pub mod plugin_tree;
#[allow(dead_code)]
pub mod plugin_run;
#[allow(dead_code)]
pub mod plugin_view;
pub mod tailscale;
pub mod receiving;
pub mod phone;
pub mod setup_words;
pub mod accounts;
#[allow(dead_code)]
pub mod settings_index;
#[path = "../desktop/airpods/ads.rs"]
#[allow(dead_code)]
pub mod pod_ads;
