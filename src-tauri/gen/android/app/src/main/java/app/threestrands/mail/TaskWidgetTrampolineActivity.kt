package app.threestrands.mail

import android.app.Activity
import android.content.Intent
import android.os.Bundle
import java.util.concurrent.Executors

/**
 * Invisible trampoline Activity launched by collection items in the task widget.
 * Using an Activity PendingIntent template avoids Android 12+ Background Activity
 * Launch restrictions when opening tasks in MainActivity, while still allowing
 * standalone tasks to be completed silently in the background via Rust.
 */
class TaskWidgetTrampolineActivity : Activity() {

    companion object {
        const val EXTRA_ITEM_ACTION = "item_action"
        const val ACTION_OPEN = "open"
        const val ACTION_TOGGLE = "toggle"

        private val executor = Executors.newSingleThreadExecutor()
    }

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        handleIntent(intent)
        finish()
    }

    private fun handleIntent(intent: Intent?) {
        if (intent == null) return
        val itemAction = intent.getStringExtra(EXTRA_ITEM_ACTION) ?: ACTION_OPEN
        val taskId = intent.getStringExtra(TaskWidgetActionsReceiver.EXTRA_TASK_ID)
        val noteId = intent.getStringExtra(TaskWidgetActionsReceiver.EXTRA_NOTE_ID)
        val markerId = intent.getStringExtra(TaskWidgetActionsReceiver.EXTRA_MARKER_ID)
        val isNoteTask = intent.getBooleanExtra(TaskWidgetActionsReceiver.EXTRA_IS_NOTE_TASK, false)
        val widgetId = intent.getIntExtra(TaskWidgetActionsReceiver.EXTRA_WIDGET_ID, -1)

        if (itemAction == ACTION_TOGGLE && !isNoteTask && !taskId.isNullOrBlank()) {
            val appContext = applicationContext
            executor.execute {
                TaskWidgetBridge.completeTask(appContext, taskId)
                TaskWidgetProvider.refreshAll(appContext)
            }
            return
        }

        val open = Intent(this, MainActivity::class.java).apply {
            flags = Intent.FLAG_ACTIVITY_NEW_TASK or
                Intent.FLAG_ACTIVITY_CLEAR_TOP or
                Intent.FLAG_ACTIVITY_SINGLE_TOP
            putExtra("widget_action", "open_task")
            putExtra("widget_id", widgetId)
            if (isNoteTask && !noteId.isNullOrBlank() && !markerId.isNullOrBlank()) {
                putExtra("widget_note_id", noteId)
                putExtra("widget_marker_id", markerId)
            } else if (!taskId.isNullOrBlank()) {
                putExtra("widget_task_id", taskId)
            }
        }
        startActivity(open)
    }
}
