# JNA resolves native methods, callback interfaces and structure fields by name.
# Preserve the generated UniFFI ABI as well as JNA's JNI entry points.
-keep class com.sun.jna.** { *; }
-keep class academy.rawkode.dern.core.** { *; }
-keepattributes RuntimeVisibleAnnotations,AnnotationDefault,InnerClasses,EnclosingMethod

# Optional desktop types referenced by JNA are absent on Android.
-dontwarn java.awt.**
-dontwarn javax.swing.**
