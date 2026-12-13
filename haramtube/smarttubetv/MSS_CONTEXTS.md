# Prebuilt MSS/QNN contexts

`smarttubetv/local-audio/` is local-only and excluded from Git. To bundle an optional prebuilt
context in a personal `stmobileDebug` build, place each cache under:

```text
smarttubetv/local-audio/qnn-contexts/<id>/
    metadata.properties
    <QNN context cache files>
```

`metadata.properties` must contain the exact values below:

```properties
device=<Build.DEVICE>
sdk=<Build.VERSION.SDK_INT>
qnn_version=<Arrays.toString(QnnDelegate.getVersion())>
model_sha256=13da95d6d4a594242c166153a202b2023079b5519ee604a62a80080b46cfa182
```

Use the QNN version string reported by the app on the target device; it is the Java
`Arrays.toString()` representation of the delegate version. A separate cache can be included for
each device/SDK/QNN combination. Setup imports only a cache whose four metadata values match the
running device, then publishes it atomically in the app cache. Missing, malformed, or mismatched
caches are ignored and the explicit foreground setup builds a cold context instead. Do not copy
context files from one device to another unless their metadata matches that target.

The model asset is bundled separately at the root of `local-audio/`; do not put it inside a
`qnn-contexts/<id>/` directory. Neither the model nor context caches should be committed.
