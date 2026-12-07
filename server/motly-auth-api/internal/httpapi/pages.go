package httpapi

import (
	"net/http"
	"strings"
)

const pageTemplate = `<!doctype html>
<html lang="en"><head><meta charset="utf-8">
<meta name="viewport" content="width=device-width,initial-scale=1">
<title>{{TITLE}}</title>
<style>
html,body{height:100%;margin:0;background:#0b0c12;color:#f2f3f8;font-family:system-ui,-apple-system,Segoe UI,Roboto,sans-serif}
main{min-height:100%;display:flex;align-items:center;justify-content:center;padding:24px}
.card{max-width:420px;text-align:center;padding:36px 32px;border-radius:20px;background:rgba(255,255,255,.06);border:1px solid rgba(255,255,255,.12)}
h1{font-size:22px;margin:0 0 10px}p{margin:0;color:#c3c7d6;line-height:1.5}
.dot{width:12px;height:12px;border-radius:50%;background:{{COLOR}};display:inline-block;margin-bottom:16px}
</style></head><body><main><div class="card"><span class="dot"></span><h1>{{TITLE}}</h1><p>{{BODY}}</p></div></main></body></html>`

// writePage renders a static, self-contained status page. Callers must only pass fixed
// strings, never request data, so no escaping is required.
func writePage(w http.ResponseWriter, status int, title, body, color string) {
	html := strings.NewReplacer("{{TITLE}}", title, "{{BODY}}", body, "{{COLOR}}", color).Replace(pageTemplate)
	w.Header().Set("Content-Type", "text/html; charset=utf-8")
	w.WriteHeader(status)
	_, _ = w.Write([]byte(html))
}
