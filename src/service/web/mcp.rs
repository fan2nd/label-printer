use super::*;
fn tools() -> Value {
    let mut list = vec![];
    for (name,description,required) in [
 ("catalog","查询纸型和用户保存的模板",vec![]),
 ("devices","查询打印机、装纸、USB 和 BLE 状态",vec![]),
 ("preview","按打印点阵预览，index 从零开始",vec!["model","template"]),
 ("print","提交打印。重试使用相同 job_id 和参数。all 为 true 时打印全部记录，否则仅打印 index 一张。",vec!["job_id","device","model","template"]),
 ("job","查询任务和逐张链路、设备回执",vec!["id"])]{
 let props=match name{
 "preview"|"print"=>json!({"model":{"enum":["P0","P2"]},"template":{"type":"object","description":"完整的模板对象，可从 catalog 的 templates 中选取"},"rows":{"type":"array","items":{"type":"object","additionalProperties":{"type":"string"}}},"index":{"type":"integer","minimum":0},"job_id":{"type":"string","format":"uuid"},"device":{"type":"string","format":"uuid"},"preview_id":{"type":"string"},"transport":{"enum":["usb","ble"]},"copies":{"type":"integer","minimum":1},"all":{"type":"boolean"}}),
 "job"=>json!({"id":{"type":"string","format":"uuid"}}),_=>json!({})};
 list.push(json!({"name":name,"description":description,"inputSchema":{"type":"object","properties":props,"required":required}}))
 }
    json!({"tools":list})
}
pub async fn handle(headers: HeaderMap, Json(v): Json<Value>) -> Response {
    if !same_origin(&headers) {
        return StatusCode::FORBIDDEN.into_response();
    }
    if v["jsonrpc"] != "2.0" || !v["method"].is_string() {
        return Json(
            json!({"jsonrpc":"2.0","id":null,"error":{"code":-32600,"message":"Invalid Request"}}),
        )
        .into_response();
    }
    if v.get("id").is_none() {
        return StatusCode::ACCEPTED.into_response();
    }
    let result = match v["method"].as_str().unwrap_or_default() {
        "initialize" => Some(
            json!({"protocolVersion":"2025-06-18","capabilities":{"tools":{}},"serverInfo":{"name":"LabelPrinter","version":env!("CARGO_PKG_VERSION")}}),
        ),
        "ping" => Some(json!({})),
        "tools/list" => Some(tools()),
        "tools/call" => {
            let name = v["params"]["name"].as_str().unwrap_or_default();
            if !matches!(name, "catalog" | "devices" | "preview" | "print" | "job") {
                None
            } else {
                let result = execute(name.into(), v["params"]["arguments"].clone()).await;
                let mut content = vec![];
                let failed = result.is_err();
                let text = match result {
                    Ok(mut data) => {
                        // The interactive layer cache includes ink outside the print window.
                        // MCP returns only the final, clipped page as an image.
                        if let Some(layers) = data.get_mut("items").and_then(Value::as_array_mut) {
                            for layer in layers.iter_mut().filter_map(Value::as_object_mut) {
                                layer.remove("image");
                            }
                        }
                        if let Some(image) = data.get_mut("image") {
                            if let Some(s) = image
                                .as_str()
                                .and_then(|s| s.strip_prefix("data:image/png;base64,"))
                            {
                                content
                                    .push(json!({"type":"image","mimeType":"image/png","data":s}))
                            }
                            image.take();
                        }
                        data.to_string()
                    }
                    Err(e) => e,
                };
                content.push(json!({"type":"text","text":text}));
                Some(json!({"content":content,"isError":failed}))
            }
        }
        _ => None,
    };
    match result{Some(r)=>Json(json!({"jsonrpc":"2.0","id":v["id"],"result":r})),None=>Json(json!({"jsonrpc":"2.0","id":v["id"],"error":{"code":-32601,"message":"Method or tool not found"}}))}.into_response()
}
