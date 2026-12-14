(function () {
  try {
    var params = new URLSearchParams(window.location.search);
    var w = params.get('window');
    if (
      w === 'dictation_hud' ||
      w === 'tray_popover' ||
      w === 'permission_guide' ||
      w === 'confirm_overlay' ||
      w === 'reply_toast'
    ) {
      document.documentElement.dataset.overlayWindow = 'true';
    }
  } catch (_err) {}
})();
