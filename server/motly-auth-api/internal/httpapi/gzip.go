package httpapi

import (
	"compress/gzip"
	"io"
	"net/http"
	"strings"
	"sync"
)

var gzipWriterPool = sync.Pool{
	New: func() any {
		w, _ := gzip.NewWriterLevel(io.Discard, gzip.DefaultCompression)
		return w
	},
}

// gzipMiddleware transparently compresses compressible text/JSON/SVG responses
// when the client advertises Accept-Encoding: gzip. Streaming audio and binary
// image formats (WebP/PNG/JPEG) are passed through untouched.
func gzipMiddleware(next http.Handler) http.Handler {
	return http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		if r.Method == http.MethodHead || !acceptsGzip(r.Header.Get("Accept-Encoding")) {
			next.ServeHTTP(w, r)
			return
		}
		if strings.HasSuffix(r.URL.Path, "/stream") {
			next.ServeHTTP(w, r)
			return
		}

		gw := &gzipResponseWriter{ResponseWriter: w}
		defer gw.Close()
		next.ServeHTTP(gw, r)
	})
}

func acceptsGzip(header string) bool {
	for _, part := range strings.Split(header, ",") {
		enc := strings.TrimSpace(part)
		name, params, _ := strings.Cut(enc, ";")
		if !strings.EqualFold(strings.TrimSpace(name), "gzip") {
			continue
		}
		if strings.Contains(strings.ToLower(params), "q=0") && !strings.Contains(strings.ToLower(params), "q=0.") {
			return false
		}
		return true
	}
	return false
}

func isCompressibleContentType(ct string) bool {
	if ct == "" {
		return false
	}
	media, _, _ := strings.Cut(strings.ToLower(ct), ";")
	media = strings.TrimSpace(media)
	switch {
	case strings.HasPrefix(media, "text/"):
		return true
	case media == "application/json",
		media == "application/javascript",
		media == "application/xml",
		media == "image/svg+xml":
		return true
	default:
		return false
	}
}

type gzipResponseWriter struct {
	http.ResponseWriter
	gz          *gzip.Writer
	decided     bool
	compressing bool
	status      int
}

func (w *gzipResponseWriter) decide(status int, sample []byte) {
	if w.decided {
		return
	}
	w.decided = true
	w.status = status

	h := w.Header()
	if status == http.StatusNoContent || status == http.StatusNotModified || (status >= 100 && status < 200) {
		w.ResponseWriter.WriteHeader(status)
		return
	}
	if h.Get("Content-Encoding") != "" {
		w.ResponseWriter.WriteHeader(status)
		return
	}

	ct := h.Get("Content-Type")
	if ct == "" && len(sample) > 0 {
		ct = http.DetectContentType(sample)
		h.Set("Content-Type", ct)
	}

	if !isCompressibleContentType(ct) {
		w.ResponseWriter.WriteHeader(status)
		return
	}

	h.Del("Content-Length")
	h.Set("Content-Encoding", "gzip")
	h.Add("Vary", "Accept-Encoding")
	w.compressing = true
	w.ResponseWriter.WriteHeader(status)

	gz := gzipWriterPool.Get().(*gzip.Writer)
	gz.Reset(w.ResponseWriter)
	w.gz = gz
}

func (w *gzipResponseWriter) WriteHeader(code int) {
	if w.decided {
		return
	}
	if code == http.StatusNoContent || code == http.StatusNotModified || (code >= 100 && code < 200) {
		w.decide(code, nil)
		return
	}
	w.status = code
}

func (w *gzipResponseWriter) Write(p []byte) (int, error) {
	if !w.decided {
		status := w.status
		if status == 0 {
			status = http.StatusOK
		}
		w.decide(status, p)
	}
	if w.compressing && w.gz != nil {
		return w.gz.Write(p)
	}
	return w.ResponseWriter.Write(p)
}

func (w *gzipResponseWriter) Close() {
	if !w.decided && w.status != 0 {
		w.ResponseWriter.WriteHeader(w.status)
		w.decided = true
	}
	if w.gz != nil {
		_ = w.gz.Close()
		w.gz.Reset(io.Discard)
		gzipWriterPool.Put(w.gz)
		w.gz = nil
	}
}

func (w *gzipResponseWriter) Unwrap() http.ResponseWriter {
	return w.ResponseWriter
}
