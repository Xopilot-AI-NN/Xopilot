package dev.dioxus.main

import android.app.Service
import android.content.ComponentName
import android.content.Context
import android.content.Intent
import android.content.ServiceConnection
import android.os.*
import java.util.UUID
import java.util.concurrent.CompletableFuture

// One isolated UID per job. Only the source, argv and stdin cross Binder.
class SnippetService : Service() {
    private external fun execute(request: ByteArray): ByteArray

    private fun isolated() = if (Build.VERSION.SDK_INT >= 28) Process.isIsolated()
        else !Process.isApplicationUid(Process.myUid())

    override fun onBind(intent: Intent): IBinder? {
        if (!isolated()) return null
        val handler = Handler(mainLooper)
        var started = false
        return Messenger(Handler(mainLooper) { message ->
            val request = message.data.getByteArray("input")
            val reply = message.replyTo
            if (!started && request != null && reply != null) {
                started = true
                handler.postDelayed({ Process.killProcess(Process.myPid()) }, 6000)
                Thread(null, {
                    System.loadLibrary("main")
                    val result = execute(request)
                    try {
                        reply.send(Message.obtain().apply { data.putByteArray("output", result) })
                    } catch (_: RemoteException) {
                        // The caller cancelled the job.
                        Process.killProcess(Process.myPid())
                    }
                }, "snippet", 8L * 1024 * 1024).start()
            }
            true
        }).binder
    }

    override fun onDestroy() {
        super.onDestroy()
        if (isolated()) Process.killProcess(Process.myPid())
    }
}

class SnippetConnection(private val context: Context, private val input: ByteArray) : ServiceConnection {
    private val result = CompletableFuture<ByteArray>()
    private val reply = Messenger(Handler(Looper.getMainLooper()) {
        result.complete(it.data.getByteArray("output") ?: byteArrayOf())
        true
    })

    fun start(): Boolean {
        val intent = Intent(context, SnippetService::class.java)
        return if (Build.VERSION.SDK_INT >= 29) {
            context.bindIsolatedService(intent, Context.BIND_AUTO_CREATE,
                UUID.randomUUID().toString(), context.mainExecutor, this)
        } else {
            context.bindService(intent, this, Context.BIND_AUTO_CREATE)
        }
    }

    override fun onServiceConnected(name: ComponentName, binder: IBinder) {
        try {
            Messenger(binder).send(Message.obtain().apply {
                data.putByteArray("input", input)
                replyTo = reply
            })
        } catch (_: RemoteException) {
            result.complete(byteArrayOf())
        }
    }

    override fun onServiceDisconnected(name: ComponentName) { result.complete(byteArrayOf()) }
    override fun onBindingDied(name: ComponentName) { result.complete(byteArrayOf()) }
    override fun onNullBinding(name: ComponentName) { result.complete(byteArrayOf()) }
    fun poll(): ByteArray? = result.getNow(null)
    fun close() = context.unbindService(this)
}
