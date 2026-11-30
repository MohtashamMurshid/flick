package org.flickplayer.android.ui.theme

import androidx.compose.foundation.isSystemInDarkTheme
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.darkColorScheme
import androidx.compose.material3.lightColorScheme
import androidx.compose.runtime.Composable
import androidx.compose.ui.graphics.Color

// The accent colours of the iOS app and the brand icon.
private val Plum = Color(0xFF6F3E7D)
private val Lilac = Color(0xFFD3AEE2)
private val Amber = Color(0xFFFFB627)
private val Night = Color(0xFF27132F)

private val Light = lightColorScheme(
    primary = Plum,
    onPrimary = Color.White,
    primaryContainer = Color(0xFFF6D9FF),
    onPrimaryContainer = Night,
    secondary = Color(0xFF7A5900),
    secondaryContainer = Color(0xFFFFDEA6),
)

private val Dark = darkColorScheme(
    primary = Lilac,
    onPrimary = Color(0xFF41214D),
    primaryContainer = Color(0xFF583065),
    onPrimaryContainer = Color(0xFFF6D9FF),
    secondary = Amber,
    onSecondary = Color(0xFF412D00),
    background = Color(0xFF1A1118),
    surface = Color(0xFF1A1118),
)

@Composable
fun FlickTheme(content: @Composable () -> Unit) {
    MaterialTheme(colorScheme = if (isSystemInDarkTheme()) Dark else Light, content = content)
}
