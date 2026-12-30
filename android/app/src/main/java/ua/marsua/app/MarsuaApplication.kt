package ua.marsua.app

import android.app.Application
import ua.marsua.app.data.MarsuaRepository

class MarsuaApplication : Application() {
    lateinit var repository: MarsuaRepository
        private set

    override fun onCreate() {
        super.onCreate()
        repository = MarsuaRepository(this)
    }
}
