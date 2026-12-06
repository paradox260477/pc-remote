package ru.pcremote.app

import android.os.Bundle
import androidx.activity.ComponentActivity
import androidx.activity.compose.setContent
import androidx.activity.enableEdgeToEdge
import androidx.activity.viewModels
import ru.pcremote.app.ui.AppViewModel
import ru.pcremote.app.ui.PcRemoteApp
import ru.pcremote.app.ui.theme.PcRemoteTheme

class MainActivity : ComponentActivity() {
    private val viewModel: AppViewModel by viewModels {
        AppViewModel.factory(applicationContext)
    }

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        enableEdgeToEdge()
        setContent {
            PcRemoteTheme {
                PcRemoteApp(viewModel)
            }
        }
    }
}
