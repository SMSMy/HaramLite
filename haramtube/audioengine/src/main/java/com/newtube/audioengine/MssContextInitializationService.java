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
    static final int NOTIFICATION_ID = 7312;
    static final int FAILURE_NOTIFICATION_ID = 7313;
    private static final long PROCESS_EXIT_DELAY_MS = 300L;

    private final Handler mainHandler = new Handler(Looper.getMainLooper());
    private ExecutorService executor;
    private boolean started;
    private int lastStartId;

    @Override
    public void onCreate() {
        super.onCreate();
        createNotificationChannel();
        executor = Executors.newSingleThreadExecutor();
    }

    @Override
    public int onStartCommand(Intent intent, int flags, int startId) {
        lastStartId = startId;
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
        executor.execute(this::initialize);
        return START_NOT_STICKY;
    }

    @Override
    public void onDestroy() {
        if (executor != null) {
            executor.shutdown();
        }
        super.onDestroy();
    }

    @Nullable
    @Override
    public IBinder onBind(Intent intent) {
        return null;
    }

    private void initialize() {
        android.content.Context appContext = getApplicationContext();
        MssModelEngine.InitializationLock initLock = null;
        boolean success = false;
        String error = null;
        try {
            initLock = MssModelEngine.tryAcquireInitializationLock(appContext);
            if (initLock == null) {
                Log.w(TAG, "QNN initialization lock is already held by another process; skipping duplicate start");
                mainHandler.post(() -> {
                    if (executor != null) {
                        executor.shutdown();
                    }
                    stopForeground(STOP_FOREGROUND_REMOVE);
                    stopSelfResult(lastStartId);
                });
                return;
            }

            final int pid = Process.myPid();
            final long startedAtMs = System.currentTimeMillis();
            try {
                MssModelEngine.recordInitializationProgress(
                        appContext, 0, getString(R.string.mss_init_starting), pid, startedAtMs);
            } catch (java.io.IOException statusFailure) {
                Log.e(TAG, "Unable to persist initial QNN initialization status", statusFailure);
            }

            MssModelEngine.buildColdContext(appContext, (progress, phase) -> {
                try {
                    MssModelEngine.recordInitializationProgress(
                            appContext, progress, phase, pid, startedAtMs);
                } catch (java.io.IOException statusFailure) {
                    Log.e(TAG, "Unable to persist QNN initialization progress", statusFailure);
                }
                mainHandler.post(() -> updateNotification(phase, progress));
            });
            success = true;
        } catch (Exception | LinkageError failure) {
            error = failure.getMessage() != null ? failure.getMessage() : failure.getClass().getSimpleName();
            Log.e(TAG, "Cold QNN context initialization failed", failure);
        } finally {
            if (initLock != null) {
                if (success) {
                    try {
                        MssModelEngine.clearInitializationStatus(appContext);
                    } catch (java.io.IOException failure) {
                        Log.e(TAG, "Unable to clear completed QNN initialization status", failure);
                    }
                } else {
                    try {
                        MssModelEngine.recordInitializationFailure(appContext, error);
                    } catch (java.io.IOException statusFailure) {
                        Log.e(TAG, "Unable to persist QNN initialization failure", statusFailure);
                    }
                }
                initLock.close();
            }
        }

        boolean completed = success;
        String failureMessage = error;
        mainHandler.post(() -> {
            Intent result = new Intent(ACTION_FINISHED)
                    .setPackage(getPackageName())
                    .putExtra(EXTRA_SUCCESS, completed);
            if (failureMessage != null) {
                result.putExtra(EXTRA_ERROR, failureMessage);
            }
            sendBroadcast(result);
            if (!completed) {
                NotificationManager manager = getSystemService(NotificationManager.class);
                if (manager != null) {
                    manager.notify(FAILURE_NOTIFICATION_ID,
                            failureNotification(getString(R.string.mss_init_failed)));
                }
            }
            if (executor != null) {
                executor.shutdown();
            }
            stopForeground(STOP_FOREGROUND_REMOVE);
            stopSelfResult(lastStartId);
            mainHandler.postDelayed(() -> Process.killProcess(Process.myPid()),
                    PROCESS_EXIT_DELAY_MS);
        });
    }

    private void updateNotification(String phase, int progress) {
        NotificationManager manager = getSystemService(NotificationManager.class);
        if (manager != null) {
            manager.notify(NOTIFICATION_ID, notification(phase, progress));
        }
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

    private Notification failureNotification(String message) {
        Notification.Builder builder = Build.VERSION.SDK_INT >= Build.VERSION_CODES.O
                ? new Notification.Builder(this, CHANNEL_ID) : new Notification.Builder(this);
        return builder
                .setSmallIcon(android.R.drawable.stat_notify_error)
                .setContentTitle(getString(R.string.mss_init_notification_title))
                .setContentText(message)
                .setOngoing(false)
                .setAutoCancel(true)
                .build();
    }

    private void createNotificationChannel() {
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.O) {
            NotificationManager manager = getSystemService(NotificationManager.class);
            if (manager == null) {
                return;
            }
            NotificationChannel channel = new NotificationChannel(CHANNEL_ID,
                    getString(R.string.mss_init_channel_name), NotificationManager.IMPORTANCE_LOW);
            channel.setDescription(getString(R.string.mss_init_channel_desc));
            manager.createNotificationChannel(channel);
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
