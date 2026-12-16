# R8 rules for the release build. The app has no Java of its own (android:hasCode="false"): the
# activity is the platform's android.app.NativeActivity. Keep here anything a future Java layer
# exposes to the native library over JNI, which R8 cannot see being called.
