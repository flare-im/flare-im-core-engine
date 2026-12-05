use anyhow::Result;
use std::{fs, path::Path};

use crate::{emit_errors, fail};

pub(crate) fn verify_enterprise_compliance_gate(root: &Path) -> Result<()> {
    let mut errors = Vec::new();
    let monorepo_root = root.parent().unwrap_or_else(|| Path::new(".."));

    require_contains_all(
        &mut errors,
        &root.join("docs/enterprise-compliance.md"),
        "enterprise compliance doc",
        &[
            "Admin Write Audit Contract",
            "`x-audit-reason`",
            "`idempotency-key`",
            "Enterprise Policy Discovery",
            "`tenant_policy`",
            "`data_residency_policy`",
            "`retention_legal_policy`",
            "capability_audit_log",
            "compliance-text-check",
            "audit-log-sink",
            "recall-audit",
        ],
    );
    require_contains_all(
        &mut errors,
        &monorepo_root
            .join("flare-im-core-server/crates/flare-im-core-service-kit/src/staff_context.rs"),
        "management staff context",
        // 管理请求由各 Core 服务自己验网关签发的 Staff 签名上下文（管理网关不再有手写中间件与
        // 描述符）：只认管理网关的密钥、只认 Staff、必须落到一个具体应用。
        &[
            "pub fn management_rpc_verifier(",
            "verified staff context required",
            "management gateway context required",
            "staff context must name one concrete application",
            "application scope required",
            "staff app mismatch",
            "a_gateway_signed_staff_context_with_the_route_code_passes",
            "missing_duplicate_foreign_kid_and_non_staff_tokens_are_refused",
            "the_management_verifier_pins_staff_to_the_admin_gateway_key",
        ],
    );
    require_contains_all(
        &mut errors,
        &monorepo_root.join("flare-im-core-server/initial/schema.sql"),
        "capability audit schema",
        &[
            "CREATE TABLE capability_audit_log",
            "action TEXT NOT NULL",
            "app_id TEXT NOT NULL",
            "actor_id TEXT",
            "detail JSONB",
            "idx_capability_audit_app_time",
            "idx_capability_audit_action_time",
        ],
    );
    require_contains_all(
        &mut errors,
        &monorepo_root.join(
            "flare-im-core-server/flare-capability/src/infrastructure/postgres_write/capability_audit.rs",
        ),
        "capability audit writer",
        &[
            "PostgresCapabilityAuditLog",
            "record_policy_event",
            "INSERT INTO public.capability_audit_log",
            "tracing::error!",
        ],
    );
    require_contains_all(
        &mut errors,
        &monorepo_root.join("flare-im-core-server/config/hooks.example.toml"),
        "message compliance hook example",
        &[
            "compliance-text-check",
            "require_success = true",
            "audit-text-tagger",
            "pre_send",
        ],
    );

    emit_errors("enterprise compliance gate", errors)
}

fn require_contains_all(errors: &mut Vec<String>, path: &Path, label: &str, needles: &[&str]) {
    let Ok(text) = fs::read_to_string(path) else {
        fail(
            errors,
            format!("{label} missing or unreadable: {}", path.display()),
        );
        return;
    };

    for needle in needles {
        if !text.contains(needle) {
            fail(
                errors,
                format!("{label} missing `{needle}` in {}", path.display()),
            );
        }
    }
}
