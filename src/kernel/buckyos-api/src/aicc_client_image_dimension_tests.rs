use super::*;

fn failure_field(error: RPCErrors) -> String {
    let error = AiccError::from_krpc_error(&error).expect("detailed AICC error");
    assert_eq!(error.code, AiccErrorCode::InvalidRequest);
    error.details.unwrap()["field"].as_str().unwrap().to_owned()
}

fn text_to_image(fields: Value) -> std::result::Result<TextToImageInvokeRequest, RPCErrors> {
    let mut value = json!({"exact_model": "image@provider", "prompt": "fox"});
    value.as_object_mut().unwrap().extend(fields.as_object().unwrap().clone());
    TextToImageInvokeRequest::from_json(value)
}

fn helper(fields: Value) -> std::result::Result<TextToImageHelperRequest, RPCErrors> {
    let mut value = json!({"logical_model": "image.txt2img", "prompt": "fox"});
    value.as_object_mut().unwrap().extend(fields.as_object().unwrap().clone());
    TextToImageHelperRequest::from_json(value)
}

fn image_to_image(fields: Value) -> std::result::Result<ImageToImageRequest, RPCErrors> {
    let mut value = json!({"exact_model": "image@provider", "images": [], "prompt": "edit"});
    value.as_object_mut().unwrap().extend(fields.as_object().unwrap().clone());
    ImageToImageRequest::from_json(value)
}

#[test]
fn every_accepted_size_spelling_becomes_its_canonical_form() {
    for (input, canonical) in [
        ("1024x768", "1024x768"),
        ("1024X768", "1024x768"),
        ("1024*768", "1024x768"),
        ("01024x0768", "1024x768"),
        ("2k", "2K"),
        ("2K", "2K"),
        ("4k", "4K"),
        ("0.5k", "0.5K"),
        ("auto", "auto"),
    ] {
        let request = text_to_image(json!({"size": input})).unwrap();
        assert_eq!(request.size.as_deref(), Some(canonical), "size {input}");
        let request = text_to_image(json!({"output": {"size": input}})).unwrap();
        assert_eq!(request.output.unwrap().size.as_deref(), Some(canonical), "output.size {input}");
        let request = helper(json!({"size": input})).unwrap();
        assert_eq!(request.size.as_deref(), Some(canonical), "helper size {input}");
        let request = image_to_image(json!({"output": {"size": input}})).unwrap();
        assert_eq!(request.output.unwrap().size.as_deref(), Some(canonical), "img2img {input}");
    }
}

#[test]
fn aspect_ratio_is_kept_as_written_reduced_or_not() {
    for ratio in ["16:9", "32:18", "04:03", "21:9", "1:1"] {
        assert_eq!(
            text_to_image(json!({"aspect_ratio": ratio})).unwrap().aspect_ratio.as_deref(),
            Some(ratio)
        );
        assert_eq!(
            image_to_image(json!({"aspect_ratio": ratio})).unwrap().aspect_ratio.as_deref(),
            Some(ratio)
        );
    }
}

#[test]
fn other_spellings_are_invalid_requests_naming_the_field() {
    for size in ["", "512", "1024", "0x1024", "1024x", "x768", "1024x768x2", "-1x5", "1.5x2", "4294967296x1",
        "2KB", "K", "0K", ".5K", "1.K", "1.2.3K", "AUTO", "large"] {
        assert_eq!(failure_field(text_to_image(json!({"size": size})).unwrap_err()), "/size", "{size}");
        assert_eq!(
            failure_field(text_to_image(json!({"output": {"size": size}})).unwrap_err()),
            "/output/size",
            "{size}"
        );
        assert_eq!(failure_field(helper(json!({"size": size})).unwrap_err()), "/size", "{size}");
        assert_eq!(
            failure_field(image_to_image(json!({"output": {"size": size}})).unwrap_err()),
            "/output/size",
            "{size}"
        );
    }
    for ratio in ["16x9", "16:0", "0:1", "16:", "1.5:1", "101:1", "landscape", "16:9:1"] {
        assert_eq!(failure_field(text_to_image(json!({"aspect_ratio": ratio})).unwrap_err()), "/aspect_ratio");
        assert_eq!(failure_field(image_to_image(json!({"aspect_ratio": ratio})).unwrap_err()), "/aspect_ratio");
    }
}

#[test]
fn size_and_aspect_ratio_must_agree_within_five_percent() {
    // 1792x1024 is 1.75 against 16:9 = 1.778 (1.6% off); 1050x1000 is 5% off.
    for (ratio, size) in [("16:9", "1792x1024"), ("16:9", "1600X900"), ("32:18", "1600*900"),
        ("1:1", "1050x1000"), ("1:1", "1000x1050"), ("16:9", "2K"), ("9:16", "auto")] {
        assert!(text_to_image(json!({"aspect_ratio": ratio, "size": size})).is_ok(), "{ratio} {size}");
        assert!(helper(json!({"aspect_ratio": ratio, "size": size})).is_ok(), "{ratio} {size}");
        assert!(image_to_image(json!({"aspect_ratio": ratio, "output": {"size": size}})).is_ok(), "{ratio} {size}");
    }
    for (ratio, size) in [("1:1", "1051x1000"), ("16:9", "1024x1024"), ("16:9", "900x1600")] {
        let error = AiccError::from_krpc_error(
            &text_to_image(json!({"aspect_ratio": ratio, "size": size})).unwrap_err(),
        )
        .unwrap();
        let details = error.details.unwrap();
        assert_eq!(details["field"], "/size");
        assert_eq!(details["expected"]["aspect_ratio"], ratio);
        assert_eq!(details["actual"], size);
        assert_eq!(
            failure_field(text_to_image(json!({"aspect_ratio": ratio, "output": {"size": size}})).unwrap_err()),
            "/output/size"
        );
        assert_eq!(failure_field(helper(json!({"aspect_ratio": ratio, "size": size})).unwrap_err()), "/size");
        assert_eq!(
            failure_field(image_to_image(json!({"aspect_ratio": ratio, "output": {"size": size}})).unwrap_err()),
            "/output/size"
        );
    }
}

#[test]
fn server_entry_normalizes_before_protocol_clients_see_the_request() {
    let call = AiccCall::from_method_and_params(
        ai_methods::IMAGE_IMG2IMG,
        json!({"exact_model": "image@provider", "images": [], "prompt": "edit",
            "aspect_ratio": "16:9", "seed": 7, "negative_prompt": "blur", "quality": "high",
            "output": {"size": "1600*900"}}),
    )
    .unwrap();
    let AiccCall::ImageToImage(request) = call else { panic!("img2img") };
    assert_eq!(request.output.unwrap().size.as_deref(), Some("1600x900"));
    assert_eq!(request.seed, Some(7));
    let call = AiccCall::from_method_and_params(
        ai_methods::IMAGES_GENERATE,
        json!({"exact_model": "image@provider", "prompt": "fox", "size": "2k"}),
    )
    .unwrap();
    let AiccCall::ImagesGenerate(request) = call else { panic!("txt2img") };
    assert_eq!(request.size.as_deref(), Some("2K"));
    assert!(AiccCall::from_method_and_params(
        ai_methods::IMAGE_IMG2IMG,
        json!({"exact_model": "image@provider", "images": [], "prompt": "edit", "size": "2K"}),
    )
    .is_err());
}
