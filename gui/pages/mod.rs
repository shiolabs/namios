//! namiOS's Settings pages. General's header and the sidebar's values live in home.rs.

pub mod accounts;
pub mod agent;
pub mod agents;
pub mod app_icons;
pub mod backups;
pub mod battery;
pub mod brightness;
pub mod choice_art;
pub mod computer;
pub mod datetime;
pub mod displays;
pub mod dns;
pub mod bar_places;
pub mod fingerprints;
pub mod home;
pub mod install;
pub mod moving;
pub mod nearby;
pub mod people;
pub mod phone;
pub mod component;
pub mod community_shelf;
pub mod component_gallery;
pub mod component_tool;
pub mod preferences;
pub mod prepared;
pub mod privacy;
pub mod settings;
pub mod setup;
pub mod sharing;
pub mod sound;
pub mod startup;
pub mod storage;
pub mod studio;
pub mod tailscale;
pub mod widgets;

// So `super::` reaches the shared page helpers too.
pub use crate::pages::*;
