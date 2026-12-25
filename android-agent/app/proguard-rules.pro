# SPDX-License-Identifier: MIT OR Apache-2.0
# Keep Kotlinx Serialization models for the Workdeck / Telepane wire protocol,
# provisioning bundles, and native Rust manifest verification DTOs under R8.
-keepattributes *Annotation*, InnerClasses, Signature
-dontnote kotlinx.serialization.AnnotationsKt

-keepclassmembers class kotlinx.serialization.json.** {
    *** Companion;
}
-keepclasseswithmembers class kotlinx.serialization.json.** {
    kotlinx.serialization.KSerializer serializer(...);
}

# WireProtocol models (sealed envelopes, events, enums, telemetry, WeirOtaManifest).
-keep,includedescriptorclasses class org.workdeck.panelagent.protocol.** { *; }
-keep,includedescriptorclasses class org.workdeck.panelagent.protocol.**$$serializer { *; }
-keepclassmembers class org.workdeck.panelagent.protocol.** {
    *** Companion;
}
-keepclasseswithmembers class org.workdeck.panelagent.protocol.** {
    kotlinx.serialization.KSerializer serializer(...);
}

# ProvisioningConfig models (PanelProvisioningBundle).
-keep,includedescriptorclasses class org.workdeck.panelagent.agent.PanelProvisioningBundle { *; }
-keep,includedescriptorclasses class org.workdeck.panelagent.agent.PanelProvisioningBundle$** { *; }
-keep,includedescriptorclasses class org.workdeck.panelagent.agent.PanelProvisioningBundle$$serializer { *; }
-keepclassmembers class org.workdeck.panelagent.agent.PanelProvisioningBundle {
    *** Companion;
}
-keepclasseswithmembers class org.workdeck.panelagent.agent.PanelProvisioningBundle {
    kotlinx.serialization.KSerializer serializer(...);
}

# RustBridge JNI verification DTO (ManifestVerificationResult).
-keep,includedescriptorclasses class org.workdeck.panelagent.bridge.ManifestVerificationResult { *; }
-keep,includedescriptorclasses class org.workdeck.panelagent.bridge.ManifestVerificationResult$** { *; }
-keep,includedescriptorclasses class org.workdeck.panelagent.bridge.ManifestVerificationResult$$serializer { *; }
-keepclassmembers class org.workdeck.panelagent.bridge.ManifestVerificationResult {
    *** Companion;
}
-keepclasseswithmembers class org.workdeck.panelagent.bridge.ManifestVerificationResult {
    kotlinx.serialization.KSerializer serializer(...);
}

# Keep optional Rust JNI bridge class and native entry points (libworkdeck_android_core.so).
-keep,includedescriptorclasses class org.workdeck.panelagent.bridge.RustBridge {
    <fields>;
    native <methods>;
}

# Keep Android Activities, Services, MDM, Accessibility, and BroadcastReceiver components
# referenced from AndroidManifest.xml.
-keep class org.workdeck.panelagent.ui.MainActivity { *; }
-keep class org.workdeck.panelagent.capture.CastReceiverActivity { *; }
-keep class org.workdeck.panelagent.capture.ScreenCaptureService { *; }
-keep class org.workdeck.panelagent.agent.AgentWebSocketService { *; }
-keep class org.workdeck.panelagent.agent.BootCompletedReceiver { *; }
-keep class org.workdeck.panelagent.mdm.PanelDeviceAdminReceiver { *; }
-keep class org.workdeck.panelagent.mdm.OtaInstallResultReceiver { *; }
-keep class org.workdeck.panelagent.input.PanelAccessibilityService { *; }
