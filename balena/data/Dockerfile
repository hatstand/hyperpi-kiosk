FROM debian:trixie-slim
RUN apt-get update && apt-get install -y --no-install-recommends python3 ca-certificates \
    && rm -rf /var/lib/apt/lists/*
# uv installs the locked dependencies (uv.lock) into /app/.venv with Debian's Python.
COPY --from=ghcr.io/astral-sh/uv:0.11.32 /uv /usr/local/bin/uv
ENV UV_PYTHON_DOWNLOADS=never UV_PYTHON=python3 UV_COMPILE_BYTECODE=1 UV_LINK_MODE=copy UV_NO_CACHE=1
WORKDIR /app
COPY pyproject.toml uv.lock /app/
RUN uv sync --locked --no-dev
COPY server.py health.py /app/
COPY providers/ /app/providers/
ENV PYTHONUNBUFFERED=1
CMD ["/app/.venv/bin/python", "/app/server.py"]
