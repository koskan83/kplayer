# Called from native code.
-keep class app.kplayer.Core { *; }
-keep class dev.jdtech.mpv.** { *; }
-keep class org.rustls.platformverifier.** { *; }
# Bouncy Castle finds its ciphers by name; jcifs asks it for those that Android does not have.
-keep class jcifs.** { *; }
-keep class org.bouncycastle.jcajce.provider.** { *; }
-keep class org.bouncycastle.jce.provider.** { *; }
# Kerberos and the like, which Android does not have and kplayer does not use.
-dontwarn javax.naming.**
-dontwarn javax.security.auth.kerberos.**
-dontwarn javax.security.auth.callback.**
-dontwarn javax.security.auth.login.**
-dontwarn javax.servlet.**
-dontwarn org.ietf.jgss.**
-dontwarn org.slf4j.impl.**
-dontwarn sun.security.**
