package ua.marsua.app

import android.Manifest
import android.content.pm.PackageManager
import android.graphics.Color
import android.os.Build
import android.os.Bundle
import androidx.activity.ComponentActivity
import androidx.activity.SystemBarStyle
import androidx.activity.compose.setContent
import androidx.activity.enableEdgeToEdge
import androidx.core.content.ContextCompat
import ua.marsua.app.service.MonitorService
import ua.marsua.app.ui.MarsuaApp
import ua.marsua.app.ui.MarsuaTheme

class MainActivity : ComponentActivity() {
    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        enableEdgeToEdge(
            statusBarStyle = SystemBarStyle.dark(Color.TRANSPARENT),
            navigationBarStyle = SystemBarStyle.dark(Color.TRANSPARENT),
        )
        val repo = (application as MarsuaApplication).repository
        if (repo.state.value.config.backgroundMonitor) {
            if (hasNotificationPermission()) {
                MonitorService.start(this)
            } else {
                repo.updateConfig(repo.state.value.config.copy(backgroundMonitor = false))
            }
        }
        setContent {
            MarsuaTheme {
                MarsuaApp(repository = repo)
            }
        }
    }

    private fun hasNotificationPermission(): Boolean =
        Build.VERSION.SDK_INT < Build.VERSION_CODES.TIRAMISU ||
            ContextCompat.checkSelfPermission(this, Manifest.permission.POST_NOTIFICATIONS) ==
            PackageManager.PERMISSION_GRANTED

    override fun onStart() {
        super.onStart()
        (application as MarsuaApplication).repository.setUiForeground(true)
    }

    override fun onStop() {
        (application as MarsuaApplication).repository.setUiForeground(false)
        super.onStop()
    }
}
