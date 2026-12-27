package app.threestrands.mail

import android.widget.FrameLayout
import android.widget.RemoteViews
import androidx.test.ext.junit.runners.AndroidJUnit4
import androidx.test.platform.app.InstrumentationRegistry
import org.junit.Test
import org.junit.runner.RunWith

@RunWith(AndroidJUnit4::class)
class TaskWidgetLayoutTest {
    @Test
    fun widgetLayoutsInflateThroughRemoteViews() {
        val instrumentation = InstrumentationRegistry.getInstrumentation()
        val context = instrumentation.targetContext
        val layouts = listOf(
            R.layout.widget_tasks_layout,
            R.layout.widget_tasks_preview,
            R.layout.widget_task_item,
            R.layout.widget_task_item_compact
        )

        instrumentation.runOnMainSync {
            for (layout in layouts) {
                RemoteViews(context.packageName, layout).apply(context, FrameLayout(context))
            }
        }
    }
}
