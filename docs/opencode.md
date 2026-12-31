# Using Pith with OpenCode (Offline & LAN-Only)

1. Import a local GGUF coding model:
   ```bash
   pith models import /path/to/qwen2.5-coder-7b-q4_k_m.gguf
   ```
2. Create a scoped API key (copy the printed secret once):
   ```bash
   pith keys create --name opencode --scope inference --scope models:read --rpm 60
   ```
3. Start Pith (loopback default — never reachable from the internet):
   ```bash
   pith serve --host 127.0.0.1 --port 1234
   ```
   Or explicit private LAN mode (RFC1918/ULA only, mandatory API key):
   ```bash
   pith serve --lan --host 192.168.1.25 --port 1234
   ```
4. Configure OpenCode to point to your local Pith gateway:
   ```json
   {
     "provider": {
       "pith": {
         "npm": "@ai-sdk/openai-compatible",
         "name": "Pith Local (LAN-Only)",
         "options": {
           "baseURL": "http://127.0.0.1:1234/v1",
           "apiKey": "{env:PITH_API_KEY}"
         },
         "models": {
           "your-imported-model-name": {
             "name": "Local GGUF Model"
           }
         }
       }
     }
   }
   ```
5. Disconnect from the internet and run OpenCode normally — zero cloud calls occur.
