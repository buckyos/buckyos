pub use buckyos_node_control::process_util::*;

pub fn hide_child_console_async(
    command: &mut tokio::process::Command,
) -> &mut tokio::process::Command {
    #[cfg(windows)]
    {
        command.creation_flags(windows_no_window_creation_flags());
    }
    command
}
