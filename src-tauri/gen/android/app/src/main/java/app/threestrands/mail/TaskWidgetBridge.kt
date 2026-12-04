package app.threestrands.mail

import android.content.Context
import android.util.Log
import java.io.File

object TaskWidgetBridge {
    private const val TAG = "TaskWidgetBridge"

    @Volatile
    private var loaded = false

    private fun ensureLoaded(): Boolean {
        if (loaded) return true
        return try {
            System.loadLibrary("threestrands_lib")
            loaded = true
            true
        } catch (t: Throwable) {
            Log.e(TAG, "Failed to load native library threestrands_lib", t)
            false
        }
    }

    @JvmStatic
    external fun completeStandaloneTask(dbPath: String, taskId: String): Boolean

    fun completeTask(context: Context, taskId: String): Boolean {
        if (taskId.isBlank() || !ensureLoaded()) return false
        val dbFile = File(context.dataDir, "threestrands.sqlite")
        if (!dbFile.exists()) return false
        return try {
            completeStandaloneTask(dbFile.absolutePath, taskId)
        } catch (t: Throwable) {
            Log.e(TAG, "Failed to complete task $taskId via Rust bridge", t)
            false
        }
    }
}
