package flare_core_harmony_cangjie_sdk.adapter

import encoding.json.JsonObject as CjJsonObject
import flare_core_harmony_cangjie_sdk.model.*

// GENERATED. Do not edit by hand.

public func pluginHostProfileToJson(request: PluginHostProfile): String {
    let json = CjJsonObject()
    jsonPutString(json, "platform", request.platform)
    jsonPutRaw(json, "kitVocabulary", request.kitVocabulary)
    match (request.nativeAllowlist) {
        case Some(value) => jsonPutRaw(json, "nativeAllowlist", value)
        case None => ()
    }
    match (request.sealedKinds) {
        case Some(value) => jsonPutRaw(json, "sealedKinds", value)
        case None => ()
    }
    match (request.protectedViewer) {
        case Some(value) => jsonPutBool(json, "protectedViewer", value)
        case None => ()
    }
    match (request.flowModalStack) {
        case Some(value) => jsonPutBool(json, "flowModalStack", value)
        case None => ()
    }
    match (request.bundleRuntime) {
        case Some(value) => jsonPutRaw(json, "bundleRuntime", value)
        case None => ()
    }
    return json.toJsonString()
}

public func pluginCapabilityCompletionToJson(request: PluginCapabilityCompletion): String {
    let json = CjJsonObject()
    jsonPutRaw(json, "requestId", request.requestId.toString())
    match (request.result) {
        case Some(value) => jsonPutRaw(json, "result", value)
        case None => ()
    }
    return json.toJsonString()
}

public func pluginProtectedFileReadRequestToJson(request: PluginProtectedFileReadRequest): String {
    let json = CjJsonObject()
    jsonPutRaw(json, "requestId", request.requestId.toString())
    return json.toJsonString()
}

public func pluginProtectedFileFromJson(raw: String): PluginProtectedFile {
    let json = jsonObjectFromRaw(raw)
    let contentType = match (json.get("contentType")) {
        case Some(value) => value.asString().getValue()
        case None => throw Exception("PluginProtectedFile.contentType must be a string")
    }
    let bytes = match (json.get("bytes")) {
        case Some(value) => value.asArray()
        case None => throw Exception("PluginProtectedFile.bytes must be an array of bytes")
    }
    for (item in bytes.getItems()) {
        let byte = item.asInt().getValue()
        if (byte < 0 || byte > 255) {
            throw Exception("PluginProtectedFile.bytes must be an array of bytes")
        }
    }
    return PluginProtectedFile(contentType: contentType, bytes: bytes.toJsonString())
}
