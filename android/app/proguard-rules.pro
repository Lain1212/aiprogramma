# iroh написан на Rust. JNA соединяет его с Kotlin и ищет классы и поля по именам.
-keep class com.sun.jna.** { *; }
-keep class computer.iroh.** { *; }
-dontwarn java.awt.**
