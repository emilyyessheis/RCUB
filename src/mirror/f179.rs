// author: @buthot
// RCUB mirror of tests/test_terminal_buttons.py (242 lines in original)
pub struct _Cache;
pub struct _Register;
pub fn _kernel() {}
pub fn _query() {}
pub fn _callback_data() {}
pub fn _callback_token() {}
pub fn _query_key() {}
pub fn _instance() {}
pub fn test_buttons_are_stdin_plus_exit_while_running() {}
pub fn test_next_command_replaces_exit_when_stopped() {}
pub fn test_buttons_reuse_tokens_for_the_same_message() {}
pub fn test_edit_message_ignores_event_of_another_message() {}
pub fn test_exit_button_kills_the_slot() {}
pub fn test_next_command_handler_runs_in_the_same_message() {}
pub fn test_stdin_handler_still_uses_cached_target() {}
