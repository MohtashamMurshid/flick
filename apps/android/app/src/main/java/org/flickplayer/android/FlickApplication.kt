package org.flickplayer.android

import android.app.Application
import kotlinx.coroutines.MainScope
import org.flickplayer.android.library.KeystoreTokenVault
import org.flickplayer.android.library.LibraryStore

class FlickApplication : Application() {
    /** Outlives the activity, so a position saved on close still reaches its server. */
    private val scope = MainScope()

    val store: LibraryStore by lazy { LibraryStore(this, KeystoreTokenVault(this), scope) }
}
