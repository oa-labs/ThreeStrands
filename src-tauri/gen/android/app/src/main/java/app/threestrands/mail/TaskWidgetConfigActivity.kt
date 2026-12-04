package app.threestrands.mail

import android.appwidget.AppWidgetManager
import android.content.Context
import android.content.Intent
import android.os.Bundle
import android.widget.ArrayAdapter
import android.widget.CheckBox
import android.widget.RadioGroup
import android.widget.SeekBar
import android.widget.Spinner
import android.widget.TextView
import androidx.appcompat.app.AppCompatActivity
import android.view.View
import android.widget.Button

class TaskWidgetConfigActivity : AppCompatActivity() {

    private var appWidgetId: Int = AppWidgetManager.INVALID_APPWIDGET_ID
    private lateinit var prefs: WidgetPrefs

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        setResult(RESULT_CANCELED)

        // Determine if this is a configure request
        appWidgetId = intent.getIntExtra(
            AppWidgetManager.EXTRA_APPWIDGET_ID,
            AppWidgetManager.INVALID_APPWIDGET_ID
        )
        if (appWidgetId == AppWidgetManager.INVALID_APPWIDGET_ID) {
            finish()
            return
        }

        setContentView(R.layout.widget_tasks_config_layout)
        prefs = WidgetPrefs.get(this)

        // Populate appearance spinner
        val spinner = findViewById<Spinner>(R.id.config_appearance_spinner)
        val appearanceOptions = arrayOf(
            getString(R.string.widget_appearance_auto),
            getString(R.string.widget_appearance_light),
            getString(R.string.widget_appearance_dark)
        )
        val adapter = ArrayAdapter(this, android.R.layout.simple_spinner_item, appearanceOptions)
        adapter.setDropDownViewResource(android.R.layout.simple_spinner_dropdown_item)
        spinner.adapter = adapter
        spinner.setSelection(prefs.getAppearance(appWidgetId))

        // Filter radio
        val filterGroup = findViewById<RadioGroup>(R.id.config_filter_group)
        val filter = prefs.getFilter(appWidgetId)
        when (filter) {
            WidgetPrefs.FILTER_TODAY -> filterGroup.check(R.id.config_filter_today)
            WidgetPrefs.FILTER_OVERDUE -> filterGroup.check(R.id.config_filter_overdue)
            else -> filterGroup.check(R.id.config_filter_all)
        }

        // Toggles
        val showIcon = findViewById<CheckBox>(R.id.config_show_icon)
        showIcon.isChecked = prefs.getShowIcon(appWidgetId)

        val compact = findViewById<CheckBox>(R.id.config_compact)
        compact.isChecked = prefs.getCompact(appWidgetId)

        val showCompleted = findViewById<CheckBox>(R.id.config_show_completed)
        showCompleted.isChecked = prefs.getShowCompleted(appWidgetId)

        // Opacity
        val opacityBar = findViewById<SeekBar>(R.id.config_opacity)
        val opacityVal = findViewById<TextView>(R.id.config_opacity_value)
        val currentOpacity = prefs.getOpacity(appWidgetId)
        opacityBar.progress = currentOpacity
        opacityVal.text = "$currentOpacity%"
        opacityBar.setOnSeekBarChangeListener(object : SeekBar.OnSeekBarChangeListener {
            override fun onProgressChanged(seekBar: SeekBar, progress: Int, fromUser: Boolean) {
                opacityVal.text = "$progress%"
            }
            override fun onStartTrackingTouch(seekBar: SeekBar?) {}
            override fun onStopTrackingTouch(seekBar: SeekBar?) {}
        })

        // Font size
        val fontGroup = findViewById<RadioGroup>(R.id.config_font_group)
        if (prefs.getFontSmall(appWidgetId)) {
            fontGroup.check(R.id.config_font_small)
        } else {
            fontGroup.check(R.id.config_font_normal)
        }

        // Buttons
        val cancel = findViewById<Button>(R.id.config_cancel)
        cancel.setOnClickListener { finish() }

        val save = findViewById<Button>(R.id.config_save)
        save.setOnClickListener {
            // Read UI state
            val selectedAppearance = spinner.selectedItemPosition
            prefs.setAppearance(appWidgetId, selectedAppearance)

            val filterSelection = when (filterGroup.checkedRadioButtonId) {
                R.id.config_filter_today -> WidgetPrefs.FILTER_TODAY
                R.id.config_filter_overdue -> WidgetPrefs.FILTER_OVERDUE
                else -> WidgetPrefs.FILTER_ALL
            }
            prefs.setFilter(appWidgetId, filterSelection)

            prefs.setShowIcon(appWidgetId, showIcon.isChecked)
            prefs.setCompact(appWidgetId, compact.isChecked)
            prefs.setShowCompleted(appWidgetId, showCompleted.isChecked)
            prefs.setOpacity(appWidgetId, opacityBar.progress)
            val fontSmall = fontGroup.checkedRadioButtonId == R.id.config_font_small
            prefs.setFontSmall(appWidgetId, fontSmall)

            // Trigger initial widget update
            TaskWidgetProvider.refreshWidget(this, appWidgetId)

            // Result OK with widget id
            val result = Intent().apply {
                putExtra(AppWidgetManager.EXTRA_APPWIDGET_ID, appWidgetId)
            }
            setResult(RESULT_OK, result)
            finish()
        }
    }
}

// Helper to launch config from widget provider if needed
fun launchWidgetConfig(context: Context, widgetId: Int) {
    val intent = Intent(context, TaskWidgetConfigActivity::class.java).apply {
        putExtra(AppWidgetManager.EXTRA_APPWIDGET_ID, widgetId)
        flags = Intent.FLAG_ACTIVITY_NEW_TASK
    }
    context.startActivity(intent)
}
