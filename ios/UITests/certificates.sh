#!/bin/sh
# A certificate for 127.0.0.1 and the authority that signed it, good for two days, into the folder given.
# No -addext: the openssl that comes with macOS may not know it.
set -eu
cd "$1"
printf 'basicConstraints=critical,CA:TRUE\nkeyUsage=critical,keyCertSign,cRLSign\n' > authority.cnf
printf 'subjectAltName=IP:127.0.0.1\nbasicConstraints=CA:FALSE\nextendedKeyUsage=serverAuth\n' > server.cnf
openssl req -newkey rsa:2048 -nodes -subj "/CN=Wickit walk authority" -keyout ca-key.pem -out ca-request.pem 2>/dev/null
openssl x509 -req -in ca-request.pem -signkey ca-key.pem -days 2 -sha256 -extfile authority.cnf -out ca.pem 2>/dev/null
openssl req -newkey rsa:2048 -nodes -subj "/CN=127.0.0.1" -keyout key.pem -out request.pem 2>/dev/null
openssl x509 -req -in request.pem -CA ca.pem -CAkey ca-key.pem -CAcreateserial -days 2 -sha256 -extfile server.cnf -out cert.pem 2>/dev/null
cat cert.pem ca.pem > chain.pem
