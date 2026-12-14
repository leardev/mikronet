# Demo

The demo is a special build of the web UI with recorded sample data. It answers every API request
itself, in the browser, so hosting it takes nothing but a web server for static files: no backend, no
database and no devices.

Visitors can open every page without signing in. Timestamps are moved to the present, and the
connections and router logs keep updating. Nothing can be changed: saving or deleting shows a message
that this is a demo.

## Run it with Docker

```bash
docker build -t mikronet-demo --build-arg DEMO=1 frontend
docker run -d --name mikronet-demo -p 8080:80 mikronet-demo
```

Then open http://localhost:8080.

## Host it as static files

```bash
DEMO=1 frontend/check.sh build
```

Upload `frontend/dist/` to any static host. Two settings matter there:

- It has to be at the root of a (sub)domain, not in a folder.
- Unknown paths such as `/devices` have to return `index.html` ("single-page app" or "rewrite" setting).

The host should also send the headers in `frontend/security-headers.conf`, which the Docker image does,
and compress JSON: the recording is 2.6 MB, or 0.3 MB compressed.

As in a normal installation, visitors' browsers load the map data from unpkg.com and the flags from
flagcdn.com.

## Update the sample data

The recording (`frontend/src/demo/recording.json`) comes from the backend's demo data. Record it again
after changing an API response or the demo data:

```bash
e2e/demo/record.sh
```

This starts a temporary backend and database in Docker, without access to your network, and takes a few
minutes. A new endpoint also has to be added to `e2e/demo/record.mjs`.
