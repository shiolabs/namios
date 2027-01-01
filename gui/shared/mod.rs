//! Modules shared by Settings (nami-gui) and nami-desktop.
//! nami-desktop includes these files with `#[path]`; nami-gui re-exports them at its root.

#[allow(dead_code)]
pub mod pods;
#[allow(dead_code)]
pub mod pods_art;
pub mod wifi;
pub mod app_icon;
pub mod pairing;
pub mod sound;
#[allow(dead_code)]
pub mod shortcuts;
#[allow(dead_code)]
pub mod battery;
pub mod screen_light;
pub mod control_tiles;
pub mod widget_faces;
pub mod widget_layout;
pub mod wall;
#[allow(dead_code)]
pub mod component_files;
pub mod component_box;
#[allow(dead_code)]
pub mod component_tree;
pub mod component_desktop;
pub mod component_panels;
#[allow(dead_code)]
pub mod component_run;
pub mod acp;
pub mod agent_box;
#[path = "../../../nami/src/ai_agents.rs"]
#[allow(dead_code)]
pub mod ai_agents;
#[allow(dead_code)]
pub mod component_image;
#[allow(dead_code)]
pub mod component_view;
pub mod tailscale;
pub mod receiving;
#[allow(dead_code)]
pub mod roles;
pub mod phone;
pub mod setup_words;
pub mod accounts;
#[allow(dead_code)]
pub mod settings_index;
#[path = "../desktop/airpods/ads.rs"]
#[allow(dead_code)]
pub mod pod_ads;
