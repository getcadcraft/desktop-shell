// The suite (the eight apps' files) as an install-time asset pack for Google Play: delivered with the install as a split
// of the same app, so its files are in the application's AssetManager like the base module's (PLAY-AAB-DESIGN.md stage 2).
// build.mjs --target android --release --asset-pack stages src/main/assets/app here; without it this module is not built.
plugins {
    id("com.android.asset-pack")
}

assetPack {
    packName.set("suite")
    dynamicDelivery {
        deliveryType.set("install-time")
    }
}
