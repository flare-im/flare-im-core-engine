// MARK: - Background reach plan and diagnosis

/// A level this SDK does not know reads as foreground.
func reachPlanFromJson(_ value: [String: AnySendable]) throws -> ReachPlan {
    let context = "ReachPlan"
    let json = plainMap(value)
    return ReachPlan(
        backgroundLink: try requiredBoolField(json, "backgroundLink", context),
        level: (json["level"] as? String).flatMap(ReachLevel.init(rawValue:)) ?? .foreground,
        periodicCatchUp: try requiredBoolField(json, "periodicCatchUp", context)
    )
}

/// Checks stay strings so a new id reaches old kits; a level this SDK does not know reads as foreground.
func reachDiagnosisFromJson(_ value: [String: AnySendable]) throws -> ReachDiagnosis {
    let context = "ReachDiagnosis"
    let json = plainMap(value)
    return ReachDiagnosis(
        catchUpAlerts: try requiredUInt32Field(json, "catchUpAlerts", context),
        checks: try listOfMaps(json["checks"]).map { check in
            ReachCheck(
                action: try optionalStringField(check, "action", "ReachCheck"),
                id: try requiredStringField(check, "id", "ReachCheck"),
                status: try requiredStringField(check, "status", "ReachCheck"),
                value: try optionalStringField(check, "value", "ReachCheck")
            )
        },
        lastAlertAtMs: try optionalUInt64Field(json, "lastAlertAtMs", context),
        lastRemotePushAtMs: try optionalUInt64Field(json, "lastRemotePushAtMs", context),
        level: (json["level"] as? String).flatMap(ReachLevel.init(rawValue:)) ?? .foreground,
        report: try requiredStringField(json, "report", context),
        status: try requiredStringField(json, "status", context)
    )
}
