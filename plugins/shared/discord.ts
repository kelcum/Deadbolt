export const enum RelationshipType {
    Friend = 1,
    Blocked = 2,
    IncomingRequest = 3,
    OutgoingRequest = 4,
}

export const enum ChannelType {
    GroupDm = 3,
}

export const enum MessageType {
    Default = 0,
}

export const enum MessageFlags {
    SuppressNotifications = 1 << 12,
}
