package com.flare.im.adapter.codec

import com.flare.im.bridge.FlareSdkException
import com.flare.im.model.command.PluginProtectedFileReadRequest
import com.flare.im.model.entity.PluginCapabilityCompletion
import com.flare.im.model.entity.PluginHostProfile
import com.flare.im.model.entity.PluginProtectedFile

// GENERATED. Do not edit by hand.

fun pluginHostProfileToMap(request: PluginHostProfile): Map<String, Any?> = buildMap {
    put("platform", request.platform)
    put("kitVocabulary", request.kitVocabulary)
    request.nativeAllowlist?.let { put("nativeAllowlist", it) }
    request.sealedKinds?.let { put("sealedKinds", it) }
    request.protectedViewer?.let { put("protectedViewer", it) }
    request.flowModalStack?.let { put("flowModalStack", it) }
    request.bundleRuntime?.let { put("bundleRuntime", it) }
}

fun pluginCapabilityCompletionToMap(request: PluginCapabilityCompletion): Map<String, Any?> = buildMap {
    put("requestId", request.requestId)
    request.result?.let { put("result", it) }
}

fun pluginProtectedFileReadRequestToMap(request: PluginProtectedFileReadRequest): Map<String, Any?> =
    mapOf("requestId" to request.requestId)

fun pluginProtectedFileFromJson(json: Map<String, Any?>): PluginProtectedFile {
    val contentType = json["contentType"] as? String
        ?: throw FlareSdkException("invalidParameter", "PluginProtectedFile.contentType must be a string", "wire.decode")
    val badBytes = { FlareSdkException("invalidParameter", "PluginProtectedFile.bytes must be an array of bytes", "wire.decode") }
    val bytes = (json["bytes"] as? List<*> ?: throw badBytes()).map { value ->
        val byte = when (value) {
            is Int -> value.toLong()
            is Long -> value
            else -> throw badBytes()
        }
        if (byte !in 0L..255L) throw badBytes()
        byte.toInt()
    }
    return PluginProtectedFile(contentType = contentType, bytes = bytes)
}
