"""Shows a picture on an Omni LCD display for some seconds. Needs only Python 3.

    set OMNI_LCD_TOKEN=...            (from Settings, Other programs)
    python show_image.py picture.png [seconds]

The profile of the user returns by itself afterwards.
"""

import json
import os
import sys
import time
import urllib.error
import urllib.request

BASE = os.environ.get("OMNI_LCD_ADDRESS", "http://127.0.0.1:47632") + "/api/v1"
TOKEN = os.environ.get("OMNI_LCD_TOKEN", "")


def request(method, path, body=None, lease=None):
    headers = {"Authorization": f"Bearer {TOKEN}"}
    if lease:
        headers["X-Omni-LCD-Lease"] = lease
    if isinstance(body, dict):
        body = json.dumps(body).encode()
    call = urllib.request.Request(BASE + path, data=body, headers=headers, method=method)
    try:
        with urllib.request.urlopen(call, timeout=10) as response:
            text = response.read()
            return json.loads(text) if text else None
    except urllib.error.HTTPError as error:
        text = error.read()
        message = json.loads(text)["message"] if text else error.reason
        sys.exit(f"Omni LCD: {message}")
    except urllib.error.URLError as error:
        sys.exit(f"Omni LCD does not answer. Is the access for programs turned on? ({error.reason})")


def main():
    if len(sys.argv) < 2 or not TOKEN:
        sys.exit(__doc__)
    seconds = float(sys.argv[2]) if len(sys.argv) > 2 else 5
    with open(sys.argv[1], "rb") as file:
        picture = file.read()
    device = request("GET", "/devices")["devices"][0]
    path = f"/devices/{device['id']}"
    wish = {"source": "Python example", "duration_ms": int(seconds * 1000) + 2000}
    lease = request("POST", path + "/override", wish)["lease"]
    # "/media" instead of "/image" plays animated GIF and WebP files.
    request("POST", path + "/media", picture, lease)
    print(f"Shown on {device['name']} for {seconds:g} s")
    time.sleep(seconds)
    request("DELETE", path + "/override", lease=lease)


if __name__ == "__main__":
    main()
