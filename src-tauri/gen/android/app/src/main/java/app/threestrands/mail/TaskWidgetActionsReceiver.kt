package app.threestrands.mail

import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent
import android.database.sqlite.SQLiteDatabase
import android.database.sqlite.SQLiteOpenHelper
import java.io.File
import java.text.SimpleDateFormat
import java.util.Date
import java.util.Locale

class TaskWidgetActionsReceiver : BroadcastReceiver() {

    companion object {
        const val EXTRA_TASK_ID = "task_id"
        const val EXTRA_NOTE_ID = "note_id"
        const val EXTRA_MARKER_ID = "marker_id"
        const val EXTRA_IS_NOTE_TASK = "is_note_task"
        const val EXTRA_WIDGET_ID = "widget_id"

        fun openAppIntent(context: Context, extras: Intent? = null): Intent {
            return Intent(context, MainActivity::class.java).apply {
                flags = Intent.FLAG_ACTIVITY_NEW_TASK or Intent.FLAG_ACTIVITY_CLEAR_TOP or Intent.FLAG_ACTIVITY_SINGLE_TOP
                if (extras != null) {
                    putExtras(extras)
                }
            }
        }
    }

    override fun onReceive(context: Context, intent: Intent) {
        val widgetId = intent.getIntExtra(EXTRA_WIDGET_ID, -1)
        when (intent.action) {
            "app.threestrands.mail.action.WIDGET_ADD_TASK" -> {
                val open = openAppIntent(context).apply {
                    putExtra("widget_action", "new_task")
                    putExtra("widget_id", widgetId)
                }
                context.startActivity(open)
            }
            "app.threestrands.mail.action.WIDGET_OPEN_APP" -> {
                val open = openAppIntent(context).apply {
                    putExtra("widget_action", "open_app")
                    putExtra("widget_id", widgetId)
                }
                context.startActivity(open)
            }
            "app.threestrands.mail.action.WIDGET_OPEN_TASK" -> {
                // Fill-inIntent from list item is merged by RemoteViews
                val taskId = intent.getStringExtra(EXTRA_TASK_ID)
                val noteId = intent.getStringExtra(EXTRA_NOTE_ID)
                val markerId = intent.getStringExtra(EXTRA_MARKER_ID)
                val isNoteTask = intent.getBooleanExtra(EXTRA_IS_NOTE_TASK, false)

                val open = openAppIntent(context).apply {
                    putExtra("widget_action", "open_task")
                    putExtra("widget_id", widgetId)
                    if (isNoteTask && noteId != null && markerId != null) {
                        putExtra("widget_note_id", noteId)
                        putExtra("widget_marker_id", markerId)
                    } else if (taskId != null) {
                        putExtra("widget_task_id", taskId)
                    }
                }
                context.startActivity(open)
            }
            "app.threestrands.mail.action.WIDGET_TOGGLE_TASK" -> {
                // We don't use this as main toggle in v1; we expose for future direct completion.
                // Standalone tasks could be completed here via DB write without opening app.
                val taskId = intent.getStringExtra(EXTRA_TASK_ID)
                val isNoteTask = intent.getBooleanExtra(EXTRA_IS_NOTE_TASK, false)
                if (!isNoteTask && taskId != null) {
                    // Direct SQLite update for standalone task
                    completeStandaloneTask(context, taskId)
                    TaskWidgetProvider.refreshAll(context)
                } else {
                    // For note tasks, open the app (see patch complexity)
                    val noteId = intent.getStringExtra(EXTRA_NOTE_ID)
                    val markerId = intent.getStringExtra(EXTRA_MARKER_ID)
                    val open = openAppIntent(context).apply {
                        putExtra("widget_action", "open_task")
                        putExtra("widget_id", widgetId)
                        if (noteId != null && markerId != null) {
                            putExtra("widget_note_id", noteId)
                            putExtra("widget_marker_id", markerId)
                        }
                    }
                    context.startActivity(open)
                }
            }
            "app.threestrands.mail.action.WIDGET_REFRESH" -> {
                TaskWidgetProvider.refreshAll(context)
            }
            "app.threestrands.mail.action.WIDGET_SWITCH_FILTER" -> {
                if (widgetId != -1) {
                    val prefs = WidgetPrefs.get(context)
                    val cur = prefs.getFilter(widgetId)
                    val next = (cur + 1) % 3
                    prefs.setFilter(widgetId, next)
                    TaskWidgetProvider.refreshWidget(context, widgetId)
                } else {
                    TaskWidgetProvider.refreshAll(context)
                }
            }
        }
    }

    private fun completeStandaloneTask(context: Context, taskId: String) {
        // Open threestrands.sqlite in writable mode and update status
        // DB lives at context.dataDir/threestrands.sqlite (from Tauri app_data_dir)
        try {
            val dbFile = File(context.dataDir, "threestrands.sqlite")
            if (!dbFile.exists()) return
            // Use raw SQLiteDatabase open
            val db = SQLiteDatabase.openDatabase(
                dbFile.absolutePath,
                null,
                SQLiteDatabase.OPEN_READWRITE
            )
            try {
                db.beginTransaction()
                val now = SimpleDateFormat("yyyy-MM-dd'T'HH:mm:ss.SSS'Z'", Locale.US).format(Date())
                val cv = android.content.ContentValues().apply {
                    put("status", "completed")
                    put("completion_source", "user")
                    put("completed_at", now)
                    put("updated_at", now)
                }
                // Only update if currently open/in_progress
                val updated = db.update(
                    "tasks",
                    cv,
                    "id = ? AND status IN ('open','in_progress')",
                    arrayOf(taskId)
                )
                if (updated > 0) {
                    db.setTransactionSuccessful()
                }
                db.endTransaction()
            } finally {
                db.close()
            }
        } catch (e: Exception) {
            // Logging only, widget refresh will reflect fallback
            // In real app, could log via android.util.Log
        }
    }
}
