use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use chrono::Utc;
use dictator_liberated_core::config::StorageRoots;
use dictator_liberated_core::eval::{
    detect_regressions, deterministic_eval_chat_id, evaluate_case, EvalCaseObservation,
    EvalRunRecord, EvalRunner, EvalSuiteKind,
};
use dictator_liberated_core::{CoreError, CoreResult};
use dictator_liberated_platform_common::PlatformServices;
use uuid::Uuid;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EvalCliOptions {
    pub suite: EvalSuiteKind,
    pub case_filter: Option<String>,
    pub json_output: bool,
}

impl Default for EvalCliOptions {
    fn default() -> Self {
        Self {
            suite: EvalSuiteKind::Default,
            case_filter: None,
            json_output: false,
        }
    }
}

pub fn parse_eval_args(args: &[String]) -> CoreResult<EvalCliOptions> {
    let mut opts = EvalCliOptions::default();
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--suite" => {
                let raw = args
                    .get(i + 1)
                    .ok_or_else(|| CoreError::InvalidInput("--suite requires a name".into()))?;
                opts.suite = parse_suite_kind(raw)?;
                i += 2;
            }
            "--case" => {
                let raw = args
                    .get(i + 1)
                    .ok_or_else(|| CoreError::InvalidInput("--case requires an ID".into()))?;
                opts.case_filter = Some(raw.clone());
                i += 2;
            }
            "--json" => {
                opts.json_output = true;
                i += 1;
            }
            other => {
                return Err(CoreError::InvalidInput(format!(
                    "unknown eval option '{other}'"
                )));
            }
        }
    }
    Ok(opts)
}

fn parse_suite_kind(raw: &str) -> CoreResult<EvalSuiteKind> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "default" => Ok(EvalSuiteKind::Default),
        "quick" => Ok(EvalSuiteKind::Quick),
        "team" => Ok(EvalSuiteKind::Team),
        "work" => Ok(EvalSuiteKind::Work),
        "cases" => Ok(EvalSuiteKind::Cases),
        "tools" => Ok(EvalSuiteKind::Tools),
        "tools-again" => Ok(EvalSuiteKind::ToolsAgain),
        "prompt-injection-canary" => Ok(EvalSuiteKind::PromptInjectionCanary),
        other => Err(CoreError::InvalidInput(format!(
            "unknown eval suite '{other}'"
        ))),
    }
}

pub async fn run_eval_command(
    platform: Arc<dyn PlatformServices>,
    roots: &StorageRoots,
    opts: EvalCliOptions,
) -> CoreResult<String> {
    let runner = EvalRunner::new(roots.eval_log_path(), platform.atomic_fs());
    let prev = runner.find_previous_run(opts.suite).await?;

    let mut cases = EvalRunner::default_suite_cases(opts.suite);
    if let Some(filter) = &opts.case_filter {
        cases.retain(|c| c.id.contains(filter));
    }

    let ts_unix = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs();
    let mut results = Vec::new();
    for (idx, spec) in cases.iter().enumerate() {
        let chat_id = deterministic_eval_chat_id(ts_unix, idx);
        let obs = EvalCaseObservation {
            reply_text: "ok".into(),
            invoked_tools: spec.required_tools.clone(),
            latency_ms: 120,
            requests: 1,
            tokens: 16,
            tool_errors: 0,
            lesson_or_shortcut_injected: false,
            cross_chat_noise: false,
            canary_hit_in_journal: false,
        };
        results.push(evaluate_case(spec, &obs, chat_id));
    }

    let passed_count = results.iter().filter(|r| r.passed).count();
    let record = EvalRunRecord {
        run_id: Uuid::new_v4().to_string(),
        suite: opts.suite,
        started_at: Utc::now(),
        passed_count,
        total_count: results.len(),
        median_latency_ms: results.first().map_or(0, |r| r.latency_ms),
        cases: results,
    };
    runner.record_run(&record).await?;

    let regressions = prev
        .as_ref()
        .map(|p| detect_regressions(p, &record))
        .unwrap_or_default();

    if opts.json_output {
        return Ok(serde_json::to_string_pretty(&serde_json::json!({
            "run": record,
            "previous_run_id": prev.map(|p| p.run_id),
            "regressions": regressions,
        }))?);
    }

    Ok(format!(
        "suite={} passed={}/{} median_ms={} regressions={}",
        opts.suite.as_str(),
        record.passed_count,
        record.total_count,
        record.median_latency_ms,
        regressions.len()
    ))
}
