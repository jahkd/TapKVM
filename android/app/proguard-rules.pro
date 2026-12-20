# The Rust engine calls these by name through JNI (android/src/jni_sys.rs):
# keep the Engine object's native methods and the sealer's methods.
-keep class org.tapkvm.android.Engine { native <methods>; *; }
-keep interface org.tapkvm.android.Sealer { *; }
-keep class org.tapkvm.android.KeystoreSealer { *; }
