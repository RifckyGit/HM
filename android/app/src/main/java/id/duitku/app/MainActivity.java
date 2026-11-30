package id.duitku.app;

import android.app.Activity;
import android.app.NativeActivity;
import android.content.Intent;
import android.graphics.Insets;
import android.net.Uri;
import android.os.Build;
import android.os.Bundle;
import android.view.DisplayCutout;
import android.view.View;
import android.view.WindowInsets;

import java.io.File;
import java.io.FileInputStream;
import java.io.FileOutputStream;
import java.io.InputStream;
import java.io.OutputStream;

public class MainActivity extends NativeActivity {
    private static final int REQ_EXPORT_SAF = 4101;
    private static final int REQ_IMPORT_SAF = 4102;
    private static final float EXTRA_TOP_COMFORT_DP = 12.0f;
    private static final float MIN_TOP_INSET_DP = 36.0f;

    static {
        System.loadLibrary("duitku_app");
    }

    private volatile String pendingExportSourcePath = null;
    private volatile String pendingImportMode = "merge";
    private volatile float safeTopDp = MIN_TOP_INSET_DP + EXTRA_TOP_COMFORT_DP;
    private volatile float safeBottomDp = 0.0f;

    public static native void nativeOnSafExportComplete(boolean ok, String message);
    public static native void nativeOnSafImportPicked(String stagedPath, String mode);
    public static native void nativeOnSafeAreaChanged(float topDp, float bottomDp);

    public float getSafeTopDp() {
        return this.safeTopDp;
    }

    public float getSafeBottomDp() {
        return this.safeBottomDp;
    }

    private float readSystemDimenDp(String name, float fallbackDp) {
        int resId = getResources().getIdentifier(name, "dimen", "android");
        if (resId > 0) {
            float density = Math.max(1.0f, getResources().getDisplayMetrics().density);
            return getResources().getDimensionPixelSize(resId) / density;
        }
        return fallbackDp;
    }

    private void updateSafeInsetsFromWindowInsets(WindowInsets insets) {
        if (insets == null) {
            return;
        }
        float density = Math.max(1.0f, getResources().getDisplayMetrics().density);
        int topPx;
        int bottomPx;
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.R) {
            Insets topIn = insets.getInsets(
                    WindowInsets.Type.statusBars() | WindowInsets.Type.displayCutout()
            );
            Insets botIn = insets.getInsets(WindowInsets.Type.navigationBars());
            topPx = topIn.top;
            bottomPx = botIn.bottom;
        } else if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.P) {
            DisplayCutout cutout = insets.getDisplayCutout();
            int cutoutTop = (cutout != null) ? cutout.getSafeInsetTop() : 0;
            topPx = Math.max(insets.getSystemWindowInsetTop(), cutoutTop);
            bottomPx = insets.getSystemWindowInsetBottom();
        } else {
            topPx = insets.getSystemWindowInsetTop();
            bottomPx = insets.getSystemWindowInsetBottom();
        }

        float measuredTopDp = topPx / density;
        float fallbackStatusDp = readSystemDimenDp("status_bar_height", MIN_TOP_INSET_DP);
        this.safeTopDp = Math.max(Math.max(measuredTopDp, fallbackStatusDp), MIN_TOP_INSET_DP) + EXTRA_TOP_COMFORT_DP;
        this.safeBottomDp = Math.max(0.0f, bottomPx / density);

        try {
            nativeOnSafeAreaChanged(this.safeTopDp, this.safeBottomDp);
        } catch (UnsatisfiedLinkError ignored) {
            // Native library may still be initializing
        }
    }

    @Override
    protected void onCreate(Bundle savedInstanceState) {
        super.onCreate(savedInstanceState);

        // Compute immediate safe-area defaults before first WindowInsets dispatch
        float fallbackStatusDp = readSystemDimenDp("status_bar_height", MIN_TOP_INSET_DP);
        this.safeTopDp = Math.max(fallbackStatusDp, MIN_TOP_INSET_DP) + EXTRA_TOP_COMFORT_DP;
        this.safeBottomDp = readSystemDimenDp("navigation_bar_height", 0.0f);

        View decorView = getWindow() != null ? getWindow().getDecorView() : null;
        if (decorView != null) {
            decorView.setOnApplyWindowInsetsListener(new View.OnApplyWindowInsetsListener() {
                @Override
                public WindowInsets onApplyWindowInsets(View v, WindowInsets insets) {
                    updateSafeInsetsFromWindowInsets(insets);
                    return v.onApplyWindowInsets(insets);
                }
            });
            decorView.requestApplyInsets();
        }
    }

    // Invoked via JNI from duitku_app::android_saf::launch_saf_export
    public void openSafExport(final String defaultName, final String mimeType, final String stagedPath) {
        this.pendingExportSourcePath = stagedPath;
        runOnUiThread(new Runnable() {
            @Override
            public void run() {
                try {
                    Intent intent = new Intent(Intent.ACTION_CREATE_DOCUMENT);
                    intent.addCategory(Intent.CATEGORY_OPENABLE);
                    intent.setType(mimeType != null ? mimeType : "application/octet-stream");
                    intent.putExtra(Intent.EXTRA_TITLE, defaultName);
                    startActivityForResult(intent, REQ_EXPORT_SAF);
                } catch (Exception e) {
                    cleanupStagedExport();
                    nativeOnSafExportComplete(false, "Gagal membuka penyimpanan sistem: " + e.getMessage());
                }
            }
        });
    }

    // Invoked via JNI from duitku_app::android_saf::launch_saf_import
    public void openSafImport(final String mode) {
        this.pendingImportMode = (mode != null) ? mode : "merge";
        runOnUiThread(new Runnable() {
            @Override
            public void run() {
                try {
                    Intent intent = new Intent(Intent.ACTION_OPEN_DOCUMENT);
                    intent.addCategory(Intent.CATEGORY_OPENABLE);
                    intent.setType("*/*");
                    intent.putExtra(Intent.EXTRA_MIME_TYPES, new String[] {
                            "application/json",
                            "text/json",
                            "text/plain",
                            "application/octet-stream"
                    });
                    startActivityForResult(intent, REQ_IMPORT_SAF);
                } catch (Exception e) {
                    nativeOnSafExportComplete(false, "Gagal membuka pemilih berkas: " + e.getMessage());
                }
            }
        });
    }

    @Override
    protected void onActivityResult(int requestCode, int resultCode, Intent data) {
        super.onActivityResult(requestCode, resultCode, data);

        if (requestCode == REQ_EXPORT_SAF) {
            final String srcPath = this.pendingExportSourcePath;
            this.pendingExportSourcePath = null;

            if (resultCode != Activity.RESULT_OK || data == null || data.getData() == null || srcPath == null) {
                if (srcPath != null) {
                    new File(srcPath).delete();
                }
                nativeOnSafExportComplete(false, "Ekspor dibatalkan");
                return;
            }

            final Uri destUri = data.getData();
            new Thread(new Runnable() {
                @Override
                public void run() {
                    File srcFile = new File(srcPath);
                    try (InputStream in = new FileInputStream(srcFile);
                         OutputStream out = getContentResolver().openOutputStream(destUri, "wt")) {
                        if (out == null) {
                            throw new IllegalStateException("Tidak dapat menulis ke berkas tujuan");
                        }
                        byte[] buf = new byte[16 * 1024];
                        int n;
                        while ((n = in.read(buf)) > 0) {
                            out.write(buf, 0, n);
                        }
                        out.flush();
                        nativeOnSafExportComplete(true, "Berkas berhasil diekspor");
                    } catch (Exception e) {
                        nativeOnSafExportComplete(false, "Gagal mengekspor berkas: " + e.getMessage());
                    } finally {
                        srcFile.delete();
                    }
                }
            }, "duitku-saf-export").start();
        } else if (requestCode == REQ_IMPORT_SAF) {
            final String mode = this.pendingImportMode;
            if (resultCode != Activity.RESULT_OK || data == null || data.getData() == null) {
                return;
            }
            final Uri srcUri = data.getData();
            new Thread(new Runnable() {
                @Override
                public void run() {
                    File cacheDir = new File(getFilesDir(), "cache");
                    if (!cacheDir.exists()) {
                        cacheDir.mkdirs();
                    }
                    File staged = new File(cacheDir, "saf-import-" + System.currentTimeMillis() + ".json");
                    try (InputStream in = getContentResolver().openInputStream(srcUri);
                         OutputStream out = new FileOutputStream(staged)) {
                        if (in == null) {
                            throw new IllegalStateException("Berkas tidak dapat dibaca");
                        }
                        byte[] buf = new byte[16 * 1024];
                        int n;
                        while ((n = in.read(buf)) > 0) {
                            out.write(buf, 0, n);
                        }
                        out.flush();
                        nativeOnSafImportPicked(staged.getAbsolutePath(), mode);
                    } catch (Exception e) {
                        staged.delete();
                        nativeOnSafExportComplete(false, "Gagal membaca berkas backup: " + e.getMessage());
                    }
                }
            }, "duitku-saf-import").start();
        }
    }

    private void cleanupStagedExport() {
        final String p = this.pendingExportSourcePath;
        this.pendingExportSourcePath = null;
        if (p != null) {
            new File(p).delete();
        }
    }
}
