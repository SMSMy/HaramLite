package com.newtube.audioengine;

import android.app.Notification;
import android.app.NotificationChannel;
import android.app.NotificationManager;
import android.app.Service;
import android.content.Intent;
import android.content.pm.ServiceInfo;
import android.os.Build;
import android.os.Handler;
import android.os.IBinder;
import android.os.Looper;
import android.os.Process;
import android.util.Log;

import androidx.annotation.Nullable;

import java.util.concurrent.ExecutorService;
import java.util.concurrent.Executors;

/** Builds the cold QNN context outside the playback process, then exits. */
public final class MssContextInitializationService extends Service {
    public static final String ACTION_PROGRESS = "com.newtube.audioengine.MSS_INIT_PROGRESS";
    public static final String ACTION_FINISHED = "com.newtube.audioengine.MSS_INIT_FINISHED";
    public static final String EXTRA_SUCCESS = "success";
    public static final String EXTRA_ERROR = "error";
    public static final String EXTRA_PROGRESS = "progress";
    public static final String EXTRA_PHASE = "phase";

    private static final String TAG = "MssContextInit";
    private static final String CHANNEL_ID = "mss_context_initialization";
    private static final int NOTIFICATION_ID = 7312;

    private final Handler mainHandler = new Handler(Looper.getMainLooper());
    private ExecutorService executor;
    private boolean started;

    @Override
    public void onCreate() {
        super.onCreate();
        createNotificationChannel();
        executor = Executors.newSingleThreadExecutor();
    }

    @Override
    public int onStartCommand(Intent intent, int flags, int startId) {
        if (started) {
            return START_NOT_STICKY;
        }
        started = true;
        Notification notification = notification(getString(R.string.mss_init_starting), 0);
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.Q) {
            startForeground(NOTIFICATION_ID, notification, foregroundType());
        } else {
            startForeground(NOTIFICATION_ID, notification);
        }
        executor.execute(() -> initialize(startId));
        return START_NOT_STICKY;
    }

    @Nullable
    @Override
    public IBinder onBind(Intent intent) {
        return null;
    }

    private void initialize(int startId) {
        boolean success = false;
        String error = null;
        try {
            MssModelEngine.buildColdContext(getApplicationContext(), (progress, phase) ->
                    mainHandler.post(() -> updateNotification(phase, progress)));
            success = true;
        } catch (Exception | LinkageError failure) {
            error = failure.getMessage() != null ? failure.getMessage() : failure.getClass().getSimpleName();
            Log.e(TAG, "Cold QNN context initialization failed", failure);
        }

        boolean completed = success;
        String failureMessage = error;
        mainHandler.post(() -> {
            if (completed) {
                MssAudioPreferences.setAutoStartEnabled(this, true);
                try {
                    MssModelEngine.clearInitializationStatus(this);
                } catch (java.io.IOException failure) {
                    Log.e(TAG, "Unable to clear completed QNN initialization status", failure);
                }
            } else {
                try {
                    MssModelEngine.recordInitializationFailure(this, failureMessage);
                } catch (java.io.IOException statusFailure) {
                    Log.e(TAG, "Unable to persist QNN initialization failure", statusFailure);
                }
            }
            Intent result = new Intent(ACTION_FINISHED)
                    .setPackage(getPackageName())
                    .putExtra(EXTRA_SUCCESS, completed);
            if (failureMessage != null) {
                result.putExtra(EXTRA_ERROR, failureMessage);
            }
            sendBroadcast(result);
            if (!completed) {
                NotificationManager manager = getSystemService(NotificationManager.class);
                manager.notify(NOTIFICATION_ID, notification(getString(R.string.mss_init_failed), 0));
            }
            if (executor != null) {
                executor.shutdown();
            }
            stopForeground(STOP_FOREGROUND_REMOVE);
            stopSelfResult(startId);
            Process.killProcess(Process.myPid());
        });
    }

    private void updateNotification(String phase, int progress) {
        try {
            MssModelEngine.recordInitializationProgress(this, progress, phase);
        } catch (java.io.IOException failure) {
            Log.e(TAG, "Unable to persist QNN initialization progress", failure);
        }
        NotificationManager manager = getSystemService(NotificationManager.class);
        manager.notify(NOTIFICATION_ID, notification(phase, progress));
        sendBroadcast(new Intent(ACTION_PROGRESS)
                .setPackage(getPackageName())
                .putExtra(EXTRA_PROGRESS, progress)
                .putExtra(EXTRA_PHASE, phase));
    }

    private Notification notification(String phase, int progress) {
        Notification.Builder builder = Build.VERSION.SDK_INT >= Build.VERSION_CODES.O
                ? new Notification.Builder(this, CHANNEL_ID) : new Notification.Builder(this);
        return builder
                .setSmallIcon(android.R.drawable.stat_sys_download)
                .setContentTitle(getString(R.string.mss_init_notification_title))
                .setContentText(phase)
                .setProgress(100, progress, false)
                .setOngoing(progress < 100)
                .setOnlyAlertOnce(true)
                .build();
    }

    private void createNotificationChannel() {
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.O) {
            NotificationChannel channel = new NotificationChannel(CHANNEL_ID,
                    getString(R.string.mss_init_channel_name), NotificationManager.IMPORTANCE_LOW);
            channel.setDescription(getString(R.string.mss_init_channel_desc));
            getSystemService(NotificationManager.class).createNotificationChannel(channel);
        }
    }

    private int foregroundType() {
        if (Build.VERSION.SDK_INT >= 35) {
            return ServiceInfo.FOREGROUND_SERVICE_TYPE_MEDIA_PROCESSING;
        }
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.Q) {
            return ServiceInfo.FOREGROUND_SERVICE_TYPE_DATA_SYNC;
        }
        return 0;
    }
}
