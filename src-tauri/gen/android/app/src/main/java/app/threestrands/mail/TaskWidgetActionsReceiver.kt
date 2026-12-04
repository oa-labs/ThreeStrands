package app.threestrands.mail

import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent

class TaskWidgetActionsReceiver : BroadcastReceiver() {

    companion object {
        const val EXTRA_TASK_ID = "task_id"
        const val EXTRA_NOTE_ID = "note_id"
        const val EXTRA_MARKER_ID = "marker_id"
        const val EXTRA_IS_NOTE_TASK = "is_note_task"
        const val EXTRA_WIDGET_ID = "widget_id"
    }

    override fun onReceive(context: Context, intent: Intent) {
        val widgetId = intent.getIntExtra(EXTRA_WIDGET_ID, -1)
        when (intent.action) {
            "app.threestrands.mail.action.WIDGET_REFRESH" -> {
                if (widgetId != -1) {
                    TaskWidgetProvider.refreshWidget(context, widgetId)
                } else {
                    TaskWidgetProvider.refreshAll(context)
                }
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
}
