# kotlinx.serialization finds each @Serializable class's serializer by name.
-keepclassmembers @kotlinx.serialization.Serializable class com.arakun.wear.** {
    *** Companion;
    kotlinx.serialization.KSerializer serializer(...);
}
