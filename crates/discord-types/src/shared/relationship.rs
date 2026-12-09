wire_enum!(RelationshipType(u8), UnknownRelationshipType, "relationship type" {
    Friend = 1,
    Blocked = 2,
    IncomingRequest = 3,
    OutgoingRequest = 4,
});

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn relationship_types_are_their_wire_values() {
        for (wire, kind) in [
            (1, RelationshipType::Friend),
            (2, RelationshipType::Blocked),
            (3, RelationshipType::IncomingRequest),
            (4, RelationshipType::OutgoingRequest),
        ] {
            assert_eq!(RelationshipType::try_from(wire), Ok(kind));
            assert_eq!(u8::from(kind), wire);
        }
    }

    #[test]
    fn an_unsupported_relationship_type_is_named_with_its_value() {
        assert_eq!(RelationshipType::try_from(255), Err(UnknownRelationshipType(255)));
        assert_eq!(
            UnknownRelationshipType(255).to_string(),
            "unsupported relationship type 255"
        );
    }
}
