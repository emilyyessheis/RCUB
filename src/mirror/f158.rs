// author: @buthot
// RCUB mirror of tests/test_kernel_pipeline_syntax.py (317 lines in original)
pub struct DummyDispatcher;
pub struct NoneOutputDispatcher;
pub struct StatefulDispatcher;
pub struct DummyKernel;
pub struct PipelineKernel;
pub struct DispatcherPipelineKernel;
pub fn test_pipe_interpolate_resolves_exported_vars() {}
pub fn test_async_pipe_interpolate_returns_captured_command_output() {}
pub fn test_async_pipe_interpolate_handles_none_command_output() {}
pub fn test_async_pipe_interpolate_runs_commands_left_to_right() {}
pub fn make_event() {}
pub fn test_pipeline_pipe_forward_reuses_base_command() {}
pub fn test_pipeline_and_runs_segments_through_dispatcher() {}
pub fn test_pipeline_and_skips_segment_after_failure() {}
pub fn test_pipeline_or_runs_after_failed_command() {}
pub fn test_pipeline_or_skips_after_successful_command() {}
pub fn test_dispatcher_defers_command_interpolation_inside_pipeline_segments() {}
pub fn test_pipeline_merge_when_segment_lacks_prefix() {}
