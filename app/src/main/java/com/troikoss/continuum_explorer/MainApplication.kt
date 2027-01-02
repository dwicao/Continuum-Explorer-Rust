package com.troikoss.continuum_explorer

import android.app.Application
import coil.ImageLoader
import coil.ImageLoaderFactory
import com.troikoss.continuum_explorer.managers.IndexManager
import com.troikoss.continuum_explorer.managers.RustBridge
import com.troikoss.continuum_explorer.managers.ShizukuManager
import com.troikoss.continuum_explorer.providers.UniversalFileFetcher

class MainApplication : Application(), ImageLoaderFactory {
    override fun onCreate() {
        super.onCreate()
        RustBridge.init()
        // Background search indexing from process start (wave 7): the
        // persisted index loads instantly when present; a first-ever
        // scan runs on the Rust worker thread, watcher after.
        IndexManager.start(this)
        ShizukuManager.init(packageName)
    }

    override fun newImageLoader(): ImageLoader = ImageLoader.Builder(this)
        .components {
            add(UniversalFileFetcher.Factory())
            if (android.os.Build.VERSION.SDK_INT >= 28) {
                add(coil.decode.ImageDecoderDecoder.Factory())
            } else {
                add(coil.decode.GifDecoder.Factory())
            }
        }
        .respectCacheHeaders(enable = false)
        .build()
}
