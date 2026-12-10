# Keep JNA classes, native callbacks, and Structure field layouts required by UniFFI.
-dontwarn java.awt.**
-dontwarn javax.swing.**
-dontwarn com.sun.jna.**
-keep class com.sun.jna.** { *; }
-keepclassmembers class * extends com.sun.jna.Structure {
    public <fields>;
    public <methods>;
    public <init>(...);
}
-keep class * implements com.sun.jna.Callback { *; }
-keep class * implements com.sun.jna.Library { *; }

# Keep generated UniFFI Kotlin bindings and FFI structs/callbacks for sough-mobile.
-keep class academy.rawkode.sough.core.** { *; }
-keepclassmembers class academy.rawkode.sough.core.** { *; }
