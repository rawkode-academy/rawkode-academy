# Keep JNA and UniFFI generated native bindings and foreign callback interfaces.
-keepattributes Signature,InnerClasses,EnclosingMethod
-keep class com.sun.jna.** { *; }
-keepclassmembers class * extends com.sun.jna.** { *; }
-keepclassmembers class * implements com.sun.jna.Callback { *; }
-keep class academy.rawkode.dern.core.** { *; }
-keepclassmembers class academy.rawkode.dern.core.** { *; }
-dontwarn java.awt.**
-dontwarn javax.swing.**
