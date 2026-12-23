# SPDX-License-Identifier: MIT OR Apache-2.0
# Keep Kotlinx Serialization models for the Workdeck / Telepane wire protocol.
-keepattributes *Annotation*, InnerClasses
-dontnote kotlinx.serialization.AnnotationsKt

-keepclassmembers class kotlinx.serialization.json.** {
    *** Companion;
}
-keepclasseswithmembers class kotlinx.serialization.json.** {
    kotlinx.serialization.KSerializer serializer(...);
}
-keep,includedescriptorclasses class org.workdeck.panelagent.protocol.**$$serializer { *; }
-keepclassmembers class org.workdeck.panelagent.protocol.** {
    *** Companion;
}
-keepclasseswithmembers class org.workdeck.panelagent.protocol.** {
    kotlinx.serialization.KSerializer serializer(...);
}
-keep,includedescriptorclasses class org.workdeck.panelagent.agent.PanelProvisioningBundle** { *; }
-keepclassmembers class org.workdeck.panelagent.agent.PanelProvisioningBundle {
    *** Companion;
}
-keepclasseswithmembers class org.workdeck.panelagent.agent.PanelProvisioningBundle {
    kotlinx.serialization.KSerializer serializer(...);
}

# Keep optional Rust JNI bridge entry points (libworkdeck_android_core.so).
-keep class org.workdeck.panelagent.bridge.RustBridge {
    native <methods>;
}

# Keep Android MDM / Accessibility / Receiver components referenced from AndroidManifest.xml.
-keep class org.workdeck.panelagent.mdm.PanelDeviceAdminReceiver { *; }
-keep class org.workdeck.panelagent.mdm.OtaInstallResultReceiver { *; }
-keep class org.workdeck.panelagent.input.PanelAccessibilityService { *; }
-keep class org.workdeck.panelagent.agent.BootCompletedReceiver { *; }
