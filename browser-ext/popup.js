const ENDPOINT = "http://127.0.0.1:17420/youtube";
const toggle = document.getElementById("toggle");
const badge = document.getElementById("badge");

function render(enabled) {
  toggle.checked = enabled;
  if (enabled) {
    badge.className = "status on";
    badge.textContent = "● กำลังโชว์บน Discord";
  } else {
    badge.className = "status off";
    badge.textContent = "○ ปิดการโชว์ชั่วคราว";
  }
}

chrome.storage.local.get({ ytEnabled: true }, (data) => {
  render(data.ytEnabled);
});

toggle.addEventListener("change", () => {
  const enabled = toggle.checked;
  render(enabled);
  chrome.storage.local.set({ ytEnabled: enabled });

  if (!enabled) {
    // Immediately clear active YouTube state on local hub
    fetch(ENDPOINT, {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify({ active: false })
    }).catch(() => {});
  }
});
