package dev.dioxus.main

import android.app.Notification
import android.service.notification.NotificationListenerService
import org.json.JSONArray
import org.json.JSONObject

class DeviceNotifications : NotificationListenerService() {
    override fun onListenerConnected() {
        connected = this
    }

    override fun onListenerDisconnected() {
        if (connected === this) connected = null
    }

    override fun onDestroy() {
        if (connected === this) connected = null
        super.onDestroy()
    }

    companion object {
        @Volatile private var connected: DeviceNotifications? = null

        fun snapshot(): String? {
            val listener = connected ?: return null
            val notifications = listener.activeNotifications ?: return null
            return JSONArray().apply {
                notifications.asSequence()
                    .filter { it.notification.flags and Notification.FLAG_GROUP_SUMMARY == 0 }
                    .sortedByDescending { it.postTime }
                    .take(20)
                    .forEach { item ->
                        val notification = item.notification
                        val extras = notification.extras
                        val title = extras.getCharSequence(Notification.EXTRA_TITLE)?.toString()
                        val text = extras.getCharSequence(Notification.EXTRA_TEXT)?.toString()
                        put(JSONObject().apply {
                            put("app", item.packageName)
                            put("title", title.orEmpty().take(200))
                            put("text", text.orEmpty().take(500))
                        })
                    }
            }.toString()
        }
    }
}
