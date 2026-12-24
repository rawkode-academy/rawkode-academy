# The native app's own R8 rules. JNA and the UniFFI bindings are kept by
# :platform's consumer rules (platform/proguard-rules.pro), which every
# module that shrinks its code receives.

# Receiving passkeys from another password manager: beta01 of the library
# does not keep the classes it finds by name.
-keep class androidx.credentials.providerevents.playservices.** { *; }
