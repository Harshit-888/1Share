-keep class app.narzoshare.NativeBridge {
    *;
}
-keepclassmembers class app.narzoshare.MainActivity {
    public void openFolderPicker(java.lang.String);
    public void openAllFilesSettings();
    public void requestNotificationPermissionAndStart();
    public void startShareService();
    public void stopShareService();
    public void copyToClipboard(java.lang.String);
    public void refreshVolumes();
    public boolean hasTreeWriteGrant(java.lang.String);
    public boolean isVolumeWritable(java.lang.String);
    public boolean isVolumeAvailable(java.lang.String);
}
-keepclassmembers class app.narzoshare.ShareService {
    public void updateNotification(java.lang.String, java.lang.String);
    public void acquireTransferWakeLock();
    public void releaseTransferWakeLock();
    public java.lang.String safStatRoot(java.lang.String);
    public java.lang.String[] safListChildren(java.lang.String, java.lang.String);
    public int safOpenFd(java.lang.String, java.lang.String, java.lang.String);
    public java.lang.String safCreateDocument(java.lang.String, java.lang.String, java.lang.String, java.lang.String);
    public boolean safDeleteDocument(java.lang.String, java.lang.String);
    public boolean safRenameDocument(java.lang.String, java.lang.String, java.lang.String);
    public boolean isVolumeWritable(java.lang.String);
    public boolean isVolumeAvailable(java.lang.String);
}
