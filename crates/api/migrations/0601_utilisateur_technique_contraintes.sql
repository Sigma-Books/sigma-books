-- Un utilisateur technique ne reçoit ni appartenance, ni facteur d'authentification, ni session,
-- ni invitation, ni défi WebAuthn (L4, PR 5 ; ADR 0037 point 4 ; menaces F1.10, F1.30) : ce n'est
-- pas un compte. Contrainte de base, seconde barrière après le refus du cas d'usage
-- d'administration (`crate::courriel` refuse son adresse réservée) et le typage Cedar (le
-- principal `AgentIA` n'est ni une appartenance ni un utilisateur).
--
-- Fonction ordinaire (sans `SECURITY DEFINER`), `EXECUTE` retiré à `PUBLIC`, chemin de recherche
-- fixé. Elle lit `utilisateur` avec les droits et la RLS de l'appelant : la politique
-- `utilisateur_technique_lecture` (`0600`) lui montre toujours les lignes techniques.
CREATE FUNCTION utilisateur_non_technique() RETURNS trigger
    LANGUAGE plpgsql
    SET search_path = pg_catalog, pg_temp
AS $$
BEGIN
    IF EXISTS (SELECT 1 FROM public.utilisateur u
                WHERE u.id = NEW.utilisateur_id AND u.technique IS NOT NULL) THEN
        RAISE EXCEPTION 'un utilisateur technique n''a ni appartenance, ni facteur, ni session'
            USING ERRCODE = 'check_violation';
    END IF;
    RETURN NEW;
END
$$;
REVOKE EXECUTE ON FUNCTION utilisateur_non_technique() FROM PUBLIC;

CREATE TRIGGER appartenance_non_technique
    BEFORE INSERT OR UPDATE ON appartenance
    FOR EACH ROW EXECUTE FUNCTION utilisateur_non_technique();
CREATE TRIGGER facteur_secours_non_technique
    BEFORE INSERT OR UPDATE ON facteur_secours
    FOR EACH ROW EXECUTE FUNCTION utilisateur_non_technique();
CREATE TRIGGER code_recuperation_non_technique
    BEFORE INSERT OR UPDATE ON code_recuperation
    FOR EACH ROW EXECUTE FUNCTION utilisateur_non_technique();
CREATE TRIGGER facteur_passkey_non_technique
    BEFORE INSERT OR UPDATE ON facteur_passkey
    FOR EACH ROW EXECUTE FUNCTION utilisateur_non_technique();
CREATE TRIGGER defi_webauthn_non_technique
    BEFORE INSERT OR UPDATE ON defi_webauthn
    FOR EACH ROW EXECUTE FUNCTION utilisateur_non_technique();
CREATE TRIGGER session_non_technique
    BEFORE INSERT OR UPDATE ON session
    FOR EACH ROW EXECUTE FUNCTION utilisateur_non_technique();
-- `invitation.utilisateur_id` est facultatif (rempli à l'acceptation) : le déclencheur ne
-- s'applique qu'une fois renseigné ; le courriel, lui, ne peut pas être une adresse réservée.
CREATE TRIGGER invitation_non_technique
    BEFORE INSERT OR UPDATE ON invitation
    FOR EACH ROW WHEN (NEW.utilisateur_id IS NOT NULL)
    EXECUTE FUNCTION utilisateur_non_technique();
ALTER TABLE invitation ADD CONSTRAINT invitation_courriel_non_reserve
    CHECK (lower(courriel) NOT LIKE '%@technique.invalid');
