package main

import (
	"encoding/json"
	"fmt"
	"log"
	"net/http"
	"sync"
	"time"

	"github.com/gorilla/websocket"
)

type BoundingBox struct {
	ID         string  `json:"id"`
	X          float64 `json:"x"`
	Y          float64 `json:"y"`
	Width      float64 `json:"width"`
	Height     float64 `json:"height"`
	Label      string  `json:"label"`
	Confidence float64 `json:"confidence"`
	Color      string  `json:"color"`
}

type DetectionMessage struct {
	StreamName string        `json:"streamName"`
	Objects    []BoundingBox `json:"objects"`
	Timestamp  int64         `json:"timestamp"`
}

var upgrader = websocket.Upgrader{
	CheckOrigin: func(r *http.Request) bool { return true },
}

type Hub struct {
	clients   map[*websocket.Conn]bool
	broadcast chan DetectionMessage
	mutex     sync.Mutex
}

func newHub() *Hub {
	return &Hub{
		clients:   make(map[*websocket.Conn]bool),
		broadcast: make(chan DetectionMessage, 100),
	}
}

func (h *Hub) run() {
	for msg := range h.broadcast {
		h.mutex.Lock()
		data, err := json.Marshal(msg)
		if err == nil {
			for client := range h.clients {
				err := client.WriteMessage(websocket.TextMessage, data)
				if err != nil {
					client.Close()
					delete(h.clients, client)
				}
			}
		}
		h.mutex.Unlock()
	}
}

func main() {
	hub := newHub()
	go hub.run()

	http.HandleFunc("/ws", func(w http.ResponseWriter, r *http.Request) {
		conn, err := upgrader.Upgrade(w, r, nil)
		if err != nil {
			log.Println("Upgrade error:", err)
			return
		}
		hub.mutex.Lock()
		hub.clients[conn] = true
		hub.mutex.Unlock()
		log.Println("Cliente WebSocket conectado a Go Vision Detector")
	})

	// Simulación de pipeline de detección a 20 FPS
	go func() {
		ticker := time.NewTicker(50 * time.Millisecond)
		defer ticker.Stop()
		for range ticker.C {
			// En producción aquí se decodifica la trama RTSP con GoCV / OpenCV
			// y se emiten los rectángulos detectados de personas en movimiento.
		}
	}()

	fmt.Println("Go Vision Detector ejecutándose en puerto 1985...")
	if err := http.ListenAndServe("127.0.0.1:1985", nil); err != nil {
		log.Fatal(err)
	}
}
