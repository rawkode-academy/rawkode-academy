# Keep JNA and UniFFI generated native bindings and foreign callback interfaces.
-keepattributes Signature,InnerClasses,EnclosingMethod,SourceFile,LineNumberTable
-keep class com.sun.jna.** { *; }
-keepclassmembers class * extends com.sun.jna.** { *; }
-keepclassmembers class * implements com.sun.jna.Callback { *; }
-keep class uniffi.** { *; }
-keep class academy.rawkode.dern.core.** { *; }
-keepclassmembers class academy.rawkode.dern.core.** { *; }
-keepclassmembers class * implements academy.rawkode.dern.core.** { *; }

# Keep AndroidX Credential Manager provider & reflection-invoked classes.
-keep class androidx.credentials.** { *; }
-keepclassmembers class androidx.credentials.** { *; }
-keep class academy.rawkode.dern.credential.** { *; }
-keep class academy.rawkode.dern.autofill.** { *; }
-keep class academy.rawkode.dern.security.** { *; }
-dontwarn android.service.credentials.**
-dontwarn androidx.credentials.**

# Keep BiometricPrompt & ZXing scanner activity classes.
-keep class androidx.biometric.** { *; }
-keep class com.journeyapps.barcodescanner.** { *; }
-keep class academy.rawkode.dern.ui.SecureCaptureActivity { *; }

-dontwarn java.awt.**
-dontwarn javax.swing.**
