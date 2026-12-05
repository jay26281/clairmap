//! 终端上的无回显读取（口令输入；ADR-0036 D63 第 4、5 点）。
//!
//! `password add` 与解析结束前的口令提示都要在交互终端里读一行口令且不回显（红线 1、8：口令不进命令行参数、不留在屏幕上）。
//! 标准库没有关闭回显的接口，各平台的系统调用只在 `unix.rs` / `win.rs` 里（全部 `unsafe` 限定在那两个文件）。
//!
//! 只提供这一个函数：提示写到标准错误，读标准输入的一行。口令由调用方放进 `Zeroizing` 交给核心，平台层不保留。

use std::io;

use zeroize::Zeroizing;

/// 在标准输入上**无回显**读一行。`prompt` 先写到标准错误（不换行）。
///
/// - 标准输入是终端：关闭回显读一行，读完恢复原设置（出错与 panic 展开时也恢复），并在标准错误补一个换行
///   （用户按的回车没有回显，后续输出不能接在同一行后面）；
/// - 标准输入不是终端（管道、重定向）：不改任何设置，照常读一行——调用方应先判断是否交互，不交互时不该调用；
/// - 读到的一行去掉行尾的 `\n` 或 `\r\n`，其余字符（含首尾空白）原样保留；
/// - 输入流结束（EOF，Ctrl-D / Ctrl-Z 加回车）为 `Ok(None)`；读取失败（含输入不是合法 UTF-8）为 `Err`。
pub fn read_secret_line(prompt: &str) -> io::Result<Option<Zeroizing<String>>> {
    #[cfg(unix)]
    {
        crate::unix::read_secret_line(prompt)
    }
    #[cfg(windows)]
    {
        crate::win::read_secret_line(prompt)
    }
}
