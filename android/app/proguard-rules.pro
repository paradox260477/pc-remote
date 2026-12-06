# Keep kotlinx.serialization generated serializers.
-keepattributes *Annotation*, InnerClasses
-dontnote kotlinx.serialization.AnnotationsKt

-keepclassmembers class kotlinx.serialization.json.** {
    *** Companion;
}
-keepclasseswithmembers class kotlinx.serialization.json.** {
    kotlinx.serialization.KSerializer serializer(...);
}

-keep,includedescriptorclasses class ru.pcremote.app.**$$serializer { *; }
-keepclassmembers class ru.pcremote.app.** {
    *** Companion;
}
-keepclasseswithmembers class ru.pcremote.app.** {
    kotlinx.serialization.KSerializer serializer(...);
}
