use std::{
    path::{Path, PathBuf},
    sync::Arc,
};

use async_trait::async_trait;
use derivative::Derivative;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use ts_rs::TS;
use workspace_utils::msg_store::MsgStore;

use super::acp::{
    AcpAccessMode, AcpAgentHarness, AcpApprovalMode, AcpApprovalPolicy, AcpAuthSelection,
    AcpCapabilityProbe, AcpClientServicePolicy, AcpExecutionOptions, AcpResumePolicy,
    mcp::{AcpMcpPolicy, load_prepared_acp_mcp_config, prepare_acp_mcp_for_run},
};
use crate::{
    approvals::ExecutorApprovalService,
    command::{CmdOverrides, CommandBuildError, CommandBuilder, apply_overrides, command_is_available},
    env::ExecutionEnv,
    executors::{
        AcpModelFallback, AcpProbeAuthState, AcpProbeInterpretation, AppendPrompt,
        AvailabilityInfo, ExecutorError, ExecutorPrompt, SpawnedChild, StandardCodingAgentExecutor,
    },
    mcp_config::MemberMcpConfig,
    mcp_run::{McpRunContext, PreparedMcpRun},
};

#[derive(Derivative, Clone, Default, Serialize, Deserialize, TS, JsonSchema)]
#[derivative(Debug, PartialEq)]
pub struct Omp {
    #[serde(default)]
    pub append_prompt: AppendPrompt,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(
        description = "Model to use, as advertised by Oh My Pi (e.g., anthropic/claude-sonnet-4-6, openai/gpt-5.2, or local model id)"
    )]
    pub model: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(
        description = "Thinking effort level (off, minimal, low, medium, high, xhigh, max, auto)"
    )]
    pub thinking_effort: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub acp: Option<AcpExecutionOptions>,
    #[serde(flatten)]
    pub cmd: CmdOverrides,
    #[serde(skip)]
    #[ts(skip)]
    #[derivative(Debug = "ignore", PartialEq = "ignore")]
    pub acp_mcp_policy: AcpMcpPolicy,
    #[serde(skip)]
    #[ts(skip)]
    #[derivative(Debug = "ignore", PartialEq = "ignore")]
    pub approvals: Option<Arc<dyn ExecutorApprovalService>>,
}

impl Omp {
    const BASE_COMMAND: &'static str = "omp";
    const AUTH_ENV_VARS: &'static [&'static str] = &[
        "ANTHROPIC_API_KEY",
        "OPENAI_API_KEY",
        "GEMINI_API_KEY",
        "GOOGLE_API_KEY",
        "OPENROUTER_API_KEY",
        "XAI_API_KEY",
        "DEEPSEEK_API_KEY",
        "MISTRAL_API_KEY",
        "GROQ_API_KEY",
        "AWS_PROFILE",
        "GOOGLE_CLOUD_PROJECT",
        "OPENCODE_API_KEY",
        "CURSOR_ACCESS_TOKEN",
    ];
    const AGENT_STATE_FILES: &'static [&'static str] = &[
        "agent.db",
        "models.json",
        "models.yml",
        "config.yml",
    ];

    fn fallback_binary_in(home: Option<&Path>) -> Option<PathBuf> {
        let home = home?;
        #[cfg(windows)]
        let binary_name = "omp.exe";
        #[cfg(not(windows))]
        let binary_name = Self::BASE_COMMAND;

        [
            home.join(".local").join("bin").join(binary_name),
            home.join(".bun").join("bin").join(binary_name),
        ]
        .into_iter()
        .find(|path| path.is_file())
    }

    pub fn effective_base_command(&self) -> String {
        if self.cmd.base_command_override.is_none()
            && !command_is_available(Self::BASE_COMMAND, &self.cmd)
            && let Some(fallback) = Self::fallback_binary_in(dirs::home_dir().as_deref())
        {
            return fallback.to_string_lossy().into_owned();
        }
        Self::BASE_COMMAND.to_string()
    }

    fn build_command_builder(&self) -> Result<CommandBuilder, CommandBuildError> {
        let mut builder =
            CommandBuilder::new(self.effective_base_command()).extend_params(["--mode=acp"]);
        if self.acp.as_ref().and_then(|options| options.approval_mode)
            == Some(AcpApprovalMode::AutoAllow)
        {
            builder = builder.extend_params(["--auto-approve"]);
        }
        apply_overrides(builder, &self.cmd)
    }

    fn agent_dir_in(env: &ExecutionEnv, home: Option<&Path>) -> Option<PathBuf> {
        if let Some(dir) = env
            .get("PI_CODING_AGENT_DIR")
            .map(String::as_str)
            .map(str::trim)
            .filter(|value| !value.is_empty())
        {
            return Some(PathBuf::from(dir));
        }
        home.map(|dir| dir.join(".omp").join("agent"))
    }

    fn cli_auth_detected_in(env: &ExecutionEnv, home: Option<&Path>) -> bool {
        let Some(agent_dir) = Self::agent_dir_in(env, home) else {
            return false;
        };
        Self::AGENT_STATE_FILES.iter().any(|name| {
            std::fs::metadata(agent_dir.join(name))
                .map(|meta| meta.len() > 0)
                .unwrap_or(false)
        })
    }

    fn is_authenticated_in(&self, env: &ExecutionEnv, home: Option<&Path>) -> bool {
        let env = env.clone().with_profile(&self.cmd);
        self.authentication_detected(
            &env,
            Self::AUTH_ENV_VARS,
            Self::cli_auth_detected_in(&env, home),
        )
    }

    async fn acp_harness(&self, env: &ExecutionEnv) -> Result<AcpAgentHarness, ExecutorError> {
        let options = self.acp.clone().unwrap_or_default();
        let approval_policy = match options.approval_mode.unwrap_or_default() {
            AcpApprovalMode::Ask => AcpApprovalPolicy::Ask,
            AcpApprovalMode::AutoAllow => AcpApprovalPolicy::AutoAllow,
            AcpApprovalMode::AutoReject => AcpApprovalPolicy::AutoReject,
        };
        let additional_directories = options
            .validated_directories()
            .await
            .map_err(ExecutorError::Io)?;
        let full_access = options.access_mode.unwrap_or_default() == AcpAccessMode::FullAccess;
        let mut harness = AcpAgentHarness::new()
            .with_approval_policy(approval_policy)
            .with_resume_policy(AcpResumePolicy::RefusalMeansInvalidSession)
            .with_additional_directories(additional_directories)
            .with_client_services(AcpClientServicePolicy {
                read_text_file: true,
                write_text_file: true,
                terminal: true,
                full_access,
                ..AcpClientServicePolicy::default()
            });
        if let Some(AcpAuthSelection::MethodId { method_id }) = options.auth {
            harness = harness.with_auth_method_id(method_id);
        }
        let config_overrides = options.config_overrides.as_deref().unwrap_or_default();
        let has_model_override = config_overrides.iter().any(|selection| {
            selection.category_snapshot.as_deref() == Some("model")
                || selection.option_id.eq_ignore_ascii_case("model")
        });
        if let Some(model) = self
            .model
            .as_deref()
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .filter(|_| !has_model_override)
        {
            harness = harness.with_model(model);
        }
        let has_thought_override = config_overrides.iter().any(|selection| {
            matches!(
                selection.category_snapshot.as_deref(),
                Some("thought_level" | "reasoning_effort")
            ) || selection.option_id.eq_ignore_ascii_case("thinking")
                || selection.option_id.eq_ignore_ascii_case("thought_level")
                || selection.option_id.eq_ignore_ascii_case("reasoning_effort")
        });
        if let Some(effort) = self
            .thinking_effort
            .as_deref()
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .filter(|_| !has_thought_override)
        {
            harness = harness.with_native_thought_level_fallback(effort);
        }
        for selection in config_overrides {
            harness = harness.with_config_override(selection);
        }
        let effective = load_prepared_acp_mcp_config(env).await?;
        tracing::debug!(
            server_count = effective.servers.len(),
            config_hash = %effective.config_hash,
            "resolved effective OMP ACP MCP configuration"
        );
        Ok(harness.with_mcp_servers(effective.servers))
    }
}

#[async_trait]
impl StandardCodingAgentExecutor for Omp {
    async fn prepare_mcp_for_run(
        &mut self,
        canonical: &MemberMcpConfig,
        context: &McpRunContext,
        env: &mut ExecutionEnv,
    ) -> Result<PreparedMcpRun, ExecutorError> {
        prepare_acp_mcp_for_run(canonical, context, env, &mut self.cmd, "omp-acp-mcp")
    }

    fn overlay_acp_execution_options(&mut self, higher_priority: &AcpExecutionOptions) {
        let inherited = self.acp.clone().unwrap_or_default();
        self.acp = Some(inherited.overlay(higher_priority));
    }

    fn acp_full_access_enabled(&self) -> bool {
        self.acp
            .as_ref()
            .and_then(|options| options.access_mode)
            .unwrap_or_default()
            == AcpAccessMode::FullAccess
    }

    fn acp_model_fallback(&self) -> AcpModelFallback {
        AcpModelFallback::Allowed
    }

    fn interpret_acp_probe(&self, probe: &AcpCapabilityProbe) -> AcpProbeInterpretation {
        AcpProbeInterpretation {
            models: probe.model_ids(),
            auth_state: Some(
                if probe.auth_methods.is_empty()
                    || self.is_authenticated(&ExecutionEnv::new(
                        Default::default(),
                        false,
                        String::new(),
                    ))
                {
                    AcpProbeAuthState::Authenticated
                } else {
                    AcpProbeAuthState::Unauthenticated
                },
            ),
            model_fallback: self.acp_model_fallback(),
        }
    }

    fn is_authenticated(&self, env: &ExecutionEnv) -> bool {
        self.is_authenticated_in(env, dirs::home_dir().as_deref())
    }

    fn use_approvals(&mut self, approvals: Arc<dyn ExecutorApprovalService>) {
        self.approvals = Some(approvals);
    }

    async fn probe_acp(
        &self,
        current_dir: &Path,
        env: &ExecutionEnv,
        auth_method_id: Option<&str>,
    ) -> Result<Option<AcpCapabilityProbe>, ExecutorError> {
        let configured_auth_method_id = self.acp.as_ref().and_then(|options| match &options.auth {
            Some(AcpAuthSelection::MethodId { method_id }) => Some(method_id.clone()),
            _ => None,
        });
        let command = apply_overrides(
            CommandBuilder::new(self.effective_base_command())
                .extend_params(["--mode=acp", "--no-session"]),
            &self.cmd,
        )?
        .build_initial()?;
        Ok(Some(
            super::acp::runtime::probe_acp_command(
                command,
                current_dir,
                env,
                &self.cmd,
                auth_method_id
                    .map(str::to_string)
                    .or(configured_auth_method_id),
            )
            .await?,
        ))
    }

    async fn spawn(
        &self,
        current_dir: &Path,
        prompt: &str,
        env: &ExecutionEnv,
    ) -> Result<SpawnedChild, ExecutorError> {
        let harness = self.acp_harness(env).await?;
        let combined_prompt = self.append_prompt.combine_prompt(prompt);
        let command = self.build_command_builder()?.build_initial()?;
        harness
            .spawn_with_command(
                current_dir,
                combined_prompt,
                command,
                env,
                &self.cmd,
                self.approvals.clone(),
            )
            .await
    }

    async fn spawn_follow_up(
        &self,
        current_dir: &Path,
        prompt: &str,
        session_id: &str,
        _reset_to_message_id: Option<&str>,
        env: &ExecutionEnv,
    ) -> Result<SpawnedChild, ExecutorError> {
        let harness = self.acp_harness(env).await?;
        let combined_prompt = self.append_prompt.combine_prompt(prompt);
        let command = self.build_command_builder()?.build_follow_up(&[])?;
        harness
            .spawn_follow_up_with_command(
                current_dir,
                combined_prompt,
                session_id,
                command,
                env,
                &self.cmd,
                self.approvals.clone(),
            )
            .await
    }

    async fn spawn_structured(
        &self,
        current_dir: &Path,
        prompt: &ExecutorPrompt,
        env: &ExecutionEnv,
    ) -> Result<SpawnedChild, ExecutorError> {
        let harness = self.acp_harness(env).await?;
        let command = self.build_command_builder()?.build_initial()?;
        let mut prompt = prompt.clone();
        prompt.text = self.append_prompt.combine_prompt(&prompt.text);
        harness
            .spawn_structured_with_command(
                current_dir,
                prompt,
                command,
                env,
                &self.cmd,
                self.approvals.clone(),
            )
            .await
    }

    async fn spawn_follow_up_structured(
        &self,
        current_dir: &Path,
        prompt: &ExecutorPrompt,
        session_id: &str,
        _reset_to_message_id: Option<&str>,
        env: &ExecutionEnv,
    ) -> Result<SpawnedChild, ExecutorError> {
        let harness = self.acp_harness(env).await?;
        let command = self.build_command_builder()?.build_follow_up(&[])?;
        let mut prompt = prompt.clone();
        prompt.text = self.append_prompt.combine_prompt(&prompt.text);
        harness
            .spawn_follow_up_structured_with_command(
                current_dir,
                prompt,
                session_id,
                command,
                env,
                &self.cmd,
                self.approvals.clone(),
            )
            .await
    }

    fn normalize_logs(&self, msg_store: Arc<MsgStore>, worktree_path: &Path) {
        super::acp::normalize_logs(msg_store, worktree_path);
    }

    fn default_mcp_config_path(&self) -> Option<PathBuf> {
        dirs::home_dir().map(|home| home.join(".omp").join("agent").join("mcp.json"))
    }

    fn get_availability_info(&self) -> AvailabilityInfo {
        if command_is_available(Self::BASE_COMMAND, &self.cmd)
            || (self.cmd.base_command_override.is_none()
                && Self::fallback_binary_in(dirs::home_dir().as_deref()).is_some())
        {
            AvailabilityInfo::InstallationFound
        } else {
            AvailabilityInfo::NotFound
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn omp() -> Omp {
        Omp::default()
    }

    #[test]
    fn command_builder_uses_omp_acp_mode() {
        let mut executor = omp();
        executor.cmd.base_command_override = Some("omp".to_string());
        let (program, args) = executor
            .build_command_builder()
            .expect("build command")
            .build_initial()
            .expect("build initial")
            .into_parts_for_test();
        assert_eq!(program, "omp");
        assert_eq!(args, vec!["--mode=acp"]);
    }

    #[test]
    fn command_builder_adds_auto_approve_only_for_auto_allow() {
        let mut executor = omp();
        executor.cmd.base_command_override = Some("omp".to_string());
        executor.acp = Some(AcpExecutionOptions {
            approval_mode: Some(AcpApprovalMode::Ask),
            ..AcpExecutionOptions::default()
        });
        let (_, ask_args) = executor
            .build_command_builder()
            .expect("build ask command")
            .build_initial()
            .expect("build ask initial")
            .into_parts_for_test();
        assert!(!ask_args.contains(&"--auto-approve".to_string()));

        executor.acp = Some(AcpExecutionOptions {
            approval_mode: Some(AcpApprovalMode::AutoAllow),
            ..AcpExecutionOptions::default()
        });
        let (_, auto_args) = executor
            .build_command_builder()
            .expect("build auto command")
            .build_initial()
            .expect("build auto initial")
            .into_parts_for_test();
        assert!(auto_args.contains(&"--auto-approve".to_string()));
    }

    #[test]
    fn fallback_binary_checks_local_bin_and_bun_bin() {
        let tmp = tempfile::tempdir().expect("tempdir");
        assert_eq!(Omp::fallback_binary_in(Some(tmp.path())), None);

        #[cfg(windows)]
        let binary_name = "omp.exe";
        #[cfg(not(windows))]
        let binary_name = "omp";

        let bun_bin = tmp.path().join(".bun").join("bin");
        std::fs::create_dir_all(&bun_bin).expect("bun bin dir");
        let bun_omp = bun_bin.join(binary_name);
        std::fs::write(&bun_omp, "#!/bin/sh\n").expect("bun omp");
        assert_eq!(Omp::fallback_binary_in(Some(tmp.path())), Some(bun_omp));

        let local_bin = tmp.path().join(".local").join("bin");
        std::fs::create_dir_all(&local_bin).expect("local bin dir");
        let local_omp = local_bin.join(binary_name);
        std::fs::write(&local_omp, "#!/bin/sh\n").expect("local omp");
        assert_eq!(Omp::fallback_binary_in(Some(tmp.path())), Some(local_omp));
    }

    #[test]
    fn auth_detection_checks_env_state_files_and_agent_dir_override() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let empty_env = ExecutionEnv::new(Default::default(), false, String::new());
        assert!(!omp().is_authenticated_in(&empty_env, Some(tmp.path())));

        let mut env_with_key = empty_env.clone();
        env_with_key.insert("ANTHROPIC_API_KEY", "test-key");
        assert!(omp().is_authenticated_in(&env_with_key, Some(tmp.path())));

        let custom_dir = tmp.path().join("custom-omp");
        std::fs::create_dir_all(&custom_dir).expect("custom dir");
        std::fs::write(custom_dir.join("models.yml"), "providers: {}\n").expect("models.yml");
        let mut env_with_dir = empty_env.clone();
        env_with_dir.insert("PI_CODING_AGENT_DIR", custom_dir.to_string_lossy().as_ref());
        assert!(omp().is_authenticated_in(&env_with_dir, Some(tmp.path())));

        let default_dir = tmp.path().join(".omp").join("agent");
        std::fs::create_dir_all(&default_dir).expect("default omp agent dir");
        std::fs::write(default_dir.join("agent.db"), "sqlite-placeholder").expect("agent.db");
        assert!(omp().is_authenticated_in(&empty_env, Some(tmp.path())));
    }

    #[tokio::test]
    #[ignore = "requires a locally installed omp CLI"]
    async fn live_omp_acp_probe_discovers_capabilities_and_models() {
        let executor = omp();
        assert!(matches!(
            executor.get_availability_info(),
            AvailabilityInfo::InstallationFound | AvailabilityInfo::LoginDetected { .. }
        ));
        let tmp = tempfile::tempdir().expect("tempdir");
        let env = ExecutionEnv::new(Default::default(), false, String::new());
        let probe = executor
            .probe_acp(tmp.path(), &env, None)
            .await
            .expect("probe_acp succeeded")
            .expect("omp returns an ACP probe");
        let interpretation = executor.interpret_acp_probe(&probe);
        assert!(probe.supports_session_load, "omp should advertise loadSession");
        assert!(
            interpretation
                .models
                .as_ref()
                .is_some_and(|models| !models.is_empty()),
            "omp should advertise at least one model via ACP configOptions: {probe:?}"
        );
        assert_eq!(
            interpretation.auth_state,
            Some(AcpProbeAuthState::Authenticated)
        );
    }
}
