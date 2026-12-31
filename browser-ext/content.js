(() => {
  const ENDPOINT = "http://127.0.0.1:17420/youtube";
  let lastWasActive = false;
  let lastSentAt = 0;
  let lastSig = "";
  let ytEnabled = true;

  if (typeof chrome !== "undefined" && chrome.storage?.local) {
    chrome.storage.local.get({ ytEnabled: true }, (data) => {
      ytEnabled = data.ytEnabled;
      if (ytEnabled) send(true);
    });
    chrome.storage.onChanged.addListener((changes, area) => {
      if (area === "local" && changes.ytEnabled) {
        ytEnabled = changes.ytEnabled.newValue;
        lastSig = "";
        send(true);
      }
    });
  }

  function getInfo() {
    if (!ytEnabled) return { active: false };
    const params = new URLSearchParams(location.search);
    const videoId = location.pathname === "/watch" ? params.get("v") : null;
    if (!videoId) return { active: false };

    const video = document.querySelector("video");
    const titleEl =
      document.querySelector("ytd-watch-metadata h1 yt-formatted-string") ||
      document.querySelector("h1.title yt-formatted-string");
    const channelEl =
      document.querySelector("ytd-watch-metadata ytd-channel-name a") ||
      document.querySelector("#owner #channel-name a");

    let title = (titleEl?.textContent || document.title || "").trim();
    title = title.replace(/^\(\d+\)\s*/, "").replace(/\s*-\s*YouTube\s*$/, "").trim();
    const channel = (channelEl?.textContent || "YouTube").trim();

    return {
      active: true,
      videoId,
      title,
      channel,
      currentTime: video && Number.isFinite(video.currentTime) ? Math.floor(video.currentTime) : 0,
      duration: video && Number.isFinite(video.duration) ? Math.floor(video.duration) : 0,
      paused: video ? video.paused : false
    };
  }

  async function send(force = false) {
    const info = getInfo();
    if (!info.active) {
      if (!lastWasActive && !force) return;
      lastWasActive = false;
      lastSig = "";
    } else {
      lastWasActive = true;
      const now = Date.now();
      const sig = `${info.videoId}|${info.paused}|${info.title}`;
      if (!force && sig === lastSig && now - lastSentAt < 6000) return;
      lastSig = sig;
      lastSentAt = now;
    }

    try {
      await fetch(ENDPOINT, {
        method: "POST",
        headers: { "Content-Type": "application/json" },
        body: JSON.stringify(info)
      });
    } catch (_) {}
  }

  const hookVideo = () => {
    const v = document.querySelector("video");
    if (v && !v.__dpHooked) {
      v.__dpHooked = true;
      ["play", "pause", "seeked"].forEach((ev) => v.addEventListener(ev, () => send(true)));
    }
  };

  send(true);
  setInterval(() => {
    hookVideo();
    send(false);
  }, 2000);
  document.addEventListener("visibilitychange", () => send(true));
  window.addEventListener("yt-navigate-finish", () => setTimeout(() => send(true), 600));
})();
