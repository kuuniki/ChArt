// Stands where Tailscale Serve stands on the NAS: https in front of Wickit, saying who is asking.
// node tailnet.mjs <key.pem> <certificates.pem>
import { readFileSync } from 'node:fs'
import { request } from 'node:http'
import { createServer } from 'node:https'

const [key, cert] = process.argv.slice(2).map((file) => readFileSync(file))
const to = (req) => ({
  host: '127.0.0.1',
  port: 8095,
  method: req.method,
  path: req.url,
  headers: { ...req.headers, 'tailscale-user-login': 'walker@example.com' },
})

const server = createServer({ key, cert }, (req, res) => {
  const on = request(to(req), (answer) => {
    res.writeHead(answer.statusCode, answer.headers)
    answer.pipe(res)
  })
  on.on('error', () => res.writeHead(502).end())
  req.pipe(on)
})

// The live feed is a WebSocket: after the handshake the two ends are joined as they are.
server.on('upgrade', (req, socket, head) => {
  const on = request(to(req))
  on.on('upgrade', (answer, wickit, first) => {
    const headers = []
    for (let i = 0; i < answer.rawHeaders.length; i += 2) headers.push(`${answer.rawHeaders[i]}: ${answer.rawHeaders[i + 1]}`)
    socket.write(`HTTP/1.1 101 Switching Protocols\r\n${headers.join('\r\n')}\r\n\r\n`)
    socket.write(first)
    wickit.write(head)
    wickit.pipe(socket).pipe(wickit)
    wickit.on('error', () => socket.destroy())
    socket.on('error', () => wickit.destroy())
  })
  on.on('response', () => socket.destroy())
  on.on('error', () => socket.destroy())
  on.end()
})

server.listen(8446, '127.0.0.1')
