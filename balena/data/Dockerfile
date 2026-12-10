FROM debian:trixie-slim
RUN apt-get update && apt-get install -y --no-install-recommends python3 python3-venv ca-certificates \
    && rm -rf /var/lib/apt/lists/*
COPY requirements.txt /app/requirements.txt
RUN python3 -m venv /app/venv && /app/venv/bin/pip install --no-cache-dir -r /app/requirements.txt
COPY server.py health.py /app/
COPY providers/ /app/providers/
WORKDIR /app
ENV PYTHONUNBUFFERED=1
CMD ["/app/venv/bin/python", "/app/server.py"]
