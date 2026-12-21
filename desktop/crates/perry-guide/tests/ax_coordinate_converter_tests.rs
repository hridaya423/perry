use perry_guide::ax_models::AXCoordinateConverter;

#[test]
fn test_converts_top_left_origin_to_bottom_left_origin() {
    let rect = AXCoordinateConverter::app_kit_rect(100.0, 200.0, 80.0, 24.0, 900.0);
    assert_eq!(rect.min_x(), 100.0);
    assert_eq!(rect.max_y(), 700.0);
    assert_eq!(rect.height, 24.0);
    assert_eq!(rect.width, 80.0);
}
