#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod actions;
mod app;
mod assets;
mod catalog;
mod commands;
mod config;
mod desktop;
mod file_ops;
mod gadgets;
mod input;
mod installation;
mod jobs;
mod layout;
mod manage;
mod model;
mod renderer;
mod rules;
mod search;
mod shell;
mod shell_menu;
mod startup;
mod transfer;
mod tray;
mod update;
mod view;
mod web;
mod widgets;
mod window;

type AppResult<T = ()> = Result<T, Box<dyn std::error::Error>>;

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.first().is_some_and(|v| v == "--recover-icons") {
        if let Some(pid) = args.get(1).and_then(|v| v.parse().ok()) { desktop::watchdog(pid); }
        return;
    }
    // 安装和卸载回调必须先于单实例检查。图标恢复助手不应执行包清理。
    velopack::VelopackApp::build().set_auto_apply_on_startup(false)
        .on_before_uninstall_fast_callback(|_| startup::remove_owned_entries()).run();
    if let Err(error) = window::run(args) { window::error(None, &error.to_string()); }
}
