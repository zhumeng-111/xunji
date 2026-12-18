// 启动时不显示控制台窗口（调试构建也隐藏）。
#![cfg_attr(windows, windows_subsystem = "windows")]

fn main() {
    xunji_lib::run()
}
