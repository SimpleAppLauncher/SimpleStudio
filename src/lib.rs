//! SimpleStudio backend library: persisted settings, the llama.cpp adapter and
//! the axum API surface. The Tauri application entry point lives in `main.rs`.

pub mod api;
pub mod backend;
pub mod catalog;
pub mod chats;
pub mod downloads;
pub mod logs;
pub mod models;
pub mod settings;
pub mod single_instance;

pub mod gguf;
