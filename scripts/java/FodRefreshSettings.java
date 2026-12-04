package com.mahiro.fod;

import java.io.BufferedReader;
import java.io.InputStreamReader;
import java.lang.reflect.Method;

// A long-lived external system client avoids starting ART for every setting.
public final class FodRefreshSettings {
    private final Class<?> binderClass = Class.forName("android.os.IBinder");
    private final Class<?> managerClass = Class.forName("android.app.IActivityManager");
    private final Class<?> bundleClass = Class.forName("android.os.Bundle");
    private final Object manager = Class.forName("android.app.ActivityManager")
            .getMethod("getService").invoke(null);
    private final Object token = Class.forName("android.os.Binder").getConstructor().newInstance();
    private final Object attribution;
    private final Method call;
    private Object provider;
    private int providerUser = -1;

    private FodRefreshSettings() throws Exception {
        Class<?> attributionClass = Class.forName("android.content.AttributionSource");
        Class<?> builderClass = Class.forName("android.content.AttributionSource$Builder");
        int uid = (Integer) Class.forName("android.os.Process").getMethod("myUid").invoke(null);
        Object builder = builderClass.getConstructor(int.class).newInstance(uid);
        builderClass.getMethod("setPackageName", String.class).invoke(builder, "android");
        attribution = builderClass.getMethod("build").invoke(builder);
        call = Class.forName("android.content.IContentProvider").getMethod("call",
                attributionClass, String.class, String.class, String.class, bundleClass);
    }

    private void release() throws Exception {
        if (provider != null) {
            managerClass.getMethod("removeContentProviderExternalAsUser",
                    String.class, binderClass, int.class).invoke(manager, "settings", token, providerUser);
            provider = null;
        }
    }

    private String request(String line) throws Exception {
        if (line.equals("PING")) return "ready";
        String[] args = line.split("\t", -1);
        if (args.length != 4 && args.length != 5) throw new IllegalArgumentException("invalid request");
        boolean write = args[0].equals("PUT");
        if ((!write && !args[0].equals("GET")) || args.length != (write ? 5 : 4)
                || !(args[2].equals("system") || args[2].equals("secure"))) {
            throw new IllegalArgumentException("invalid operation");
        }
        int user = Integer.parseInt(args[1]);
        if (user < 0) throw new IllegalArgumentException("invalid user");
        if (provider == null || user != providerUser) {
            release();
            Object holder = managerClass.getMethod("getContentProviderExternal",
                    String.class, int.class, binderClass, String.class)
                    .invoke(manager, "settings", user, token, "fod-refresh");
            if (holder == null) throw new IllegalStateException("Settings provider unavailable");
            provider = holder.getClass().getField("provider").get(holder);
            providerUser = user;
        }
        Object extras = bundleClass.getConstructor().newInstance();
        bundleClass.getMethod("putInt", String.class, int.class).invoke(extras, "_user", user);
        if (write) bundleClass.getMethod("putString", String.class, String.class)
                .invoke(extras, "value", args[4].equals("null") ? null : args[4]);
        Object result = call.invoke(provider, attribution, "settings",
                (write ? "PUT_" : "GET_") + args[2], args[3], extras);
        if (write) return "written";
        String value = result == null ? null : (String) bundleClass.getMethod("getString", String.class)
                .invoke(result, "value");
        return value == null ? "null" : value;
    }

    public static void main(String[] args) {
        try {
            FodRefreshSettings client = new FodRefreshSettings();
            try {
                BufferedReader input = new BufferedReader(new InputStreamReader(System.in, "UTF-8"));
                String line;
                while ((line = input.readLine()) != null) {
                    try {
                        System.out.println("OK\t" + client.request(line));
                    } catch (Throwable error) {
                        error.printStackTrace(System.err);
                        System.out.println("ERR\t" + error.toString().replace('\n', ' ').replace('\r', ' '));
                    }
                    System.out.flush();
                }
            } finally {
                client.release();
            }
            System.exit(0);
        } catch (Throwable error) {
            error.printStackTrace(System.err);
            System.exit(1);
        }
    }
}
