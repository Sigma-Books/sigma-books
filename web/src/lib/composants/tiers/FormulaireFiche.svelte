<!--
	Fiche d'un tiers : création (en-tête seul) et modification (en-tête, identifiants légaux,
	adresses, moyens de contact). Ordre repris de Tryton (`party_form.xml:6-33` : nom, code,
	actif ; adresses et moyens de contact ; identifiants) et d'Odoo (`res_partner_views.xml` :
	nom, adresse, contact, identifiant fiscal `:188`, référence `:297`) ; le classement comptable
	(type, compte collectif) et la devise sont des choix Sigma (ADR 0031 points 1 et 4).

	Les types d'identifiants viennent du pack pays de l'API, jamais d'une liste en dur ; les
	contrôles de forme (`tiers.ts`) sont un confort : le serveur décide et son refus est affiché.
	Les valeurs personnelles ne vont ni dans l'adresse, ni dans un stockage du navigateur, ni dans
	la console. Un champ désactivé (rôle sans droit de modification) masque les boutons : le
	serveur refuse de toute façon.
-->
<script lang="ts">
	import { goto } from '$app/navigation';
	import { resolve } from '$app/paths';
	import { ErreurApi } from '#lib/api/erreurs.ts';
	import type { TypeIdentifiant } from '#lib/api/pays.ts';
	import type { Compte } from '#lib/api/referentiel.ts';
	import { creerTiers, modifierTiers, TYPES_CONTACT, type FicheTiers } from '#lib/api/tiers.ts';
	import type { Uuid } from '#lib/api/types.ts';
	import { api } from '#lib/application.ts';
	import { tick, untrack } from 'svelte';
	import { traduire } from '#lib/i18n/index.ts';
	import {
		adresseVide,
		BORNES,
		compteAdmetType,
		comptesCollectifs,
		contactVide,
		corpsCreation,
		corpsModification,
		diagnostiquerFiche,
		formulaireDepuis,
		formulaireVide,
		libelleTypeContact,
		libelleTypeIdentifiant,
		libelleTypeTiers,
		messageProbleme,
		messageTiers,
		suiteRelecture,
		typesProposes,
		typesTiersAdmis,
		type FormulaireFiche
	} from '#lib/tiers.ts';
	import '#lib/styles/editions.css';

	interface Props {
		cabinet: Uuid;
		dossier: Uuid;
		/** `null` : création d'un tiers. */
		fiche: FicheTiers | null;
		/** Plan de comptes du dossier, ou `null` s'il n'a pas pu être lu. */
		comptes: readonly Compte[] | null;
		/** Types d'identifiants légaux du pays du dossier (pack pays), ou `null` si le pack n'a pas pu être lu. */
		typesIdentifiants: readonly TypeIdentifiant[] | null;
		/** Nom du pays du dossier (ou son code), pour la légende des identifiants. */
		nomPays: string;
		/** Devises connues de l'API (suggestions), vide si le pack n'a pas été lu. */
		devises: readonly string[];
		peutModifier: boolean;
		/** Fiche rendue par une modification réussie. */
		onenregistre: (fiche: FicheTiers) => void;
	}

	let {
		cabinet,
		dossier,
		fiche,
		comptes,
		typesIdentifiants,
		nomPays,
		devises,
		peutModifier,
		onenregistre
	}: Props = $props();

	const creation = $derived(fiche === null);
	const depart = (): FormulaireFiche =>
		fiche === null ? formulaireVide() : formulaireDepuis(fiche);
	// Baseline de la modification : la fiche telle que le serveur l'a rendue.
	let avant = $state.raw<FormulaireFiche>(depart());
	let formulaire = $state<FormulaireFiche>(depart());
	// Fiche dont `avant` et `formulaire` sont partis ; une fiche reçue ensuite (relecture après une
	// action sensible) ne remplace jamais des saisies non enregistrées.
	const ficheInitiale = (): FicheTiers | null => fiche;
	let base = $state.raw<FicheTiers | null>(ficheInitiale());
	let perimee = $state(false);
	let tente = $state(false);
	let enCours = $state(false);
	let erreur = $state<ErreurApi | null>(null);
	let succes = $state(false);
	let rienAEnregistrer = $state(false);
	let formDom = $state<HTMLFormElement>();
	let zoneMessage = $state<HTMLElement>();

	$effect(() => {
		const nouvelle = fiche;
		untrack(() => {
			if (nouvelle === null || base === null || nouvelle === base) return;
			const suite = suiteRelecture({
				base,
				nouvelle,
				avant,
				courant: $state.snapshot(formulaire)
			});
			if (suite === 'perimee') {
				perimee = true;
				return;
			}
			base = nouvelle;
			if (suite === 'adopter') recharger();
		});
	});

	/** Repart de la fiche reçue : les saisies non enregistrées sont abandonnées. */
	function recharger(): void {
		if (fiche === null) return;
		base = fiche;
		avant = formulaireDepuis(fiche);
		formulaire = formulaireDepuis(fiche);
		perimee = false;
		tente = false;
	}

	// Types admis par au moins un compte collectif du plan (API : `types_tiers`) ; le type actuel de
	// la fiche reste proposé même si aucun compte ne l'admet plus (le serveur décide).
	const typesOfferts = $derived.by<readonly string[]>(() => {
		const admis = typesTiersAdmis(comptes ?? []);
		return formulaire.type === '' || admis.includes(formulaire.type)
			? admis
			: [...admis, formulaire.type];
	});

	/** Un type choisi qui n'est pas admis sur le compte déjà choisi : le compte est à rechoisir. */
	function surChangementType(): void {
		if (!compteAdmetType(comptes ?? [], formulaire.compteCollectif, formulaire.type)) {
			formulaire.compteCollectif = '';
		}
	}

	const problemes = $derived(tente ? diagnostiquerFiche(formulaire, creation) : []);
	const messagesDe = (champ: string): string[] =>
		problemes.filter((p) => p.champ === champ).map(messageProbleme);
	const idErreur = (champ: string): string => `tf-err-${champ.replace(/:/g, '-')}`;
	const decrit = (champ: string, aide?: string): string | undefined => {
		const ids = [aide, messagesDe(champ).length > 0 ? idErreur(champ) : undefined].filter(
			(v): v is string => v !== undefined
		);
		return ids.length === 0 ? undefined : ids.join(' ');
	};

	// Comptes collectifs qui admettent le type choisi (tous si aucun type n'est choisi).
	const collectifs = $derived(comptesCollectifs(comptes ?? [], formulaire.type));
	// Le compte actuel reste proposé même s'il n'est plus collectif ou actif : le serveur décide.
	const optionsComptes = $derived(
		formulaire.compteCollectif !== '' &&
			!collectifs.some((c) => c.numero === formulaire.compteCollectif)
			? [
					...collectifs.map((c) => ({ numero: c.numero, intitule: c.intitule })),
					{ numero: formulaire.compteCollectif, intitule: '' }
				]
			: collectifs.map((c) => ({ numero: c.numero, intitule: c.intitule }))
	);

	const typesUtilises = $derived(new Set(formulaire.identifiants.map((i) => i.type)));
	const typesLibres = $derived((typesIdentifiants ?? []).filter((t) => !typesUtilises.has(t.code)));

	function ajouterIdentifiant(): void {
		const libre = typesLibres[0];
		if (libre === undefined) return;
		formulaire.identifiants.push({ type: libre.code, valeur: '' });
	}

	async function montrer(): Promise<void> {
		await tick();
		const cible =
			erreur !== null || succes || rienAEnregistrer
				? zoneMessage
				: formDom?.querySelector<HTMLElement>('[aria-invalid="true"]');
		cible?.focus();
		cible?.scrollIntoView({ block: 'center' });
	}

	async function enregistrer(evenement: SubmitEvent): Promise<void> {
		evenement.preventDefault();
		if (enCours || !peutModifier || perimee) return;
		tente = true;
		erreur = null;
		succes = false;
		rienAEnregistrer = false;
		if (diagnostiquerFiche(formulaire, creation).length > 0) {
			await montrer();
			return;
		}
		enCours = true;
		try {
			if (fiche === null) {
				const creee = await creerTiers(
					api,
					cabinet,
					dossier,
					corpsCreation($state.snapshot(formulaire))
				);
				// La fiche créée s'ouvre : identifiants, adresses, contacts et coordonnées s'y ajoutent.
				await goto(resolve(`tiers/fiche/?cabinet=${cabinet}&dossier=${dossier}&tiers=${creee.id}`));
				return;
			}
			const corps = corpsModification(avant, $state.snapshot(formulaire));
			if (corps === null) {
				rienAEnregistrer = true;
			} else {
				const modifiee = await modifierTiers(api, cabinet, dossier, fiche.id, corps);
				const nouveau = formulaireDepuis(modifiee);
				avant = nouveau;
				base = modifiee;
				formulaire = formulaireDepuis(modifiee);
				tente = false;
				succes = true;
				onenregistre(modifiee);
			}
		} catch (e) {
			if (!(e instanceof ErreurApi)) throw e;
			erreur = e;
		} finally {
			enCours = false;
		}
		await montrer();
	}
</script>

<section aria-labelledby="titre-fiche">
	<h2 id="titre-fiche">{creation ? 'Nouveau tiers' : 'Fiche'}</h2>
	{#if creation}
		<p class="aide">
			Le code est définitif ; le type et le compte collectif restent modifiables ensuite (ils ne
			valent que pour les écritures futures). Les identifiants légaux, adresses, moyens de contact
			et coordonnées bancaires s’ajoutent sur la fiche une fois le tiers créé.
		</p>
	{/if}

	<div bind:this={zoneMessage} tabindex="-1" aria-live="polite">
		{#if erreur}
			<div class="message message-erreur" role="alert">
				<p>
					{creation ? 'Le tiers n’a pas été créé.' : 'La fiche n’a pas été enregistrée.'}
					{messageTiers(erreur, 'fiche')}
				</p>
			</div>
		{/if}
		{#if succes}
			<div class="message message-succes" role="status"><p>Fiche enregistrée.</p></div>
		{/if}
		{#if rienAEnregistrer}
			<div class="message message-avertissement" role="status">
				<p>Aucune modification à enregistrer.</p>
			</div>
		{/if}
	</div>

	{#if perimee}
		<div class="message message-avertissement" role="alert">
			<p>{traduire('tiers.fiche.perimee')}</p>
			<button type="button" class="bouton bouton-secondaire" onclick={recharger}>
				Recharger la fiche (abandonne mes saisies)
			</button>
		</div>
	{/if}

	{#if comptes === null}
		<div class="message message-avertissement" role="alert">
			<p>
				Le plan de comptes du dossier n’a pas pu être lu : le compte collectif ne peut pas être
				choisi. Rechargez la page.
			</p>
		</div>
	{/if}

	<form bind:this={formDom} onsubmit={enregistrer} novalidate>
		<fieldset class="sans-cadre" disabled={!peutModifier || enCours}>
			<fieldset class="groupe">
				<legend>Identité et classement</legend>

				{#if creation}
					<div class="champ">
						<label for="tf-code">Code (facultatif)</label>
						<input
							id="tf-code"
							type="text"
							autocomplete="off"
							maxlength={BORNES.code}
							aria-describedby={decrit('code', 'aide-code')}
							aria-invalid={messagesDe('code').length > 0}
							bind:value={formulaire.code}
						/>
						<span id="aide-code" class="aide">
							Numéro d’affichage du tiers, unique dans le dossier et définitif. Laissé vide, il est
							attribué par le serveur.
						</span>
						{#each messagesDe('code') as m (m)}
							<span id={idErreur('code')} class="erreur-champ" role="alert">{m}</span>
						{/each}
					</div>
				{:else if fiche}
					<p>
						Code : <strong class="mono">{fiche.code}</strong> <span class="aide">(définitif)</span>
					</p>
				{/if}

				<div class="champ">
					<label for="tf-nom">Nom</label>
					<input
						id="tf-nom"
						type="text"
						autocomplete="off"
						required
						maxlength={BORNES.nom}
						aria-describedby={decrit('nom')}
						aria-invalid={messagesDe('nom').length > 0}
						bind:value={formulaire.nom}
					/>
					{#each messagesDe('nom') as m (m)}
						<span id={idErreur('nom')} class="erreur-champ" role="alert">{m}</span>
					{/each}
				</div>

				<div class="champ">
					<label for="tf-type">Type</label>
					<select
						id="tf-type"
						required
						aria-describedby={decrit('type', 'aide-type')}
						aria-invalid={messagesDe('type').length > 0}
						bind:value={formulaire.type}
						onchange={surChangementType}
					>
						<option value="">Choisir…</option>
						{#each typesOfferts as t (t)}
							<option value={t}>{libelleTypeTiers(t)}</option>
						{/each}
					</select>
					<span id="aide-type" class="aide">
						Types admis par les comptes collectifs du plan du dossier ; le serveur contrôle que le
						type est admis sur le compte choisi.
					</span>
					{#each messagesDe('type') as m (m)}
						<span id={idErreur('type')} class="erreur-champ" role="alert">{m}</span>
					{/each}
				</div>

				<div class="champ">
					<label for="tf-compte">Compte collectif</label>
					<select
						id="tf-compte"
						required
						disabled={comptes === null}
						aria-describedby={decrit('compte', 'aide-compte')}
						aria-invalid={messagesDe('compte').length > 0}
						bind:value={formulaire.compteCollectif}
					>
						<option value="">Choisir…</option>
						{#each optionsComptes as c (c.numero)}
							<option value={c.numero}>{c.numero}{c.intitule ? ` — ${c.intitule}` : ''}</option>
						{/each}
					</select>
					<span id="aide-compte" class="aide">
						Comptes collectifs du plan du dossier qui admettent le type choisi. Le changement ne
						vaut que pour les écritures futures : aucune écriture existante n’est touchée.
					</span>
					{#each messagesDe('compte') as m (m)}
						<span id={idErreur('compte')} class="erreur-champ" role="alert">{m}</span>
					{/each}
				</div>

				<div class="champ">
					<label for="tf-devise">Devise par défaut (facultative)</label>
					<input
						id="tf-devise"
						type="text"
						autocomplete="off"
						maxlength="3"
						list="tf-devises"
						aria-describedby={decrit('devise', 'aide-devise')}
						aria-invalid={messagesDe('devise').length > 0}
						bind:value={formulaire.devise}
					/>
					<datalist id="tf-devises">
						{#each devises as d (d)}<option value={d}></option>{/each}
					</datalist>
					<span id="aide-devise" class="aide">
						Devise de saisie proposée pour ce tiers (trois lettres, norme ISO 4217).
					</span>
					{#each messagesDe('devise') as m (m)}
						<span id={idErreur('devise')} class="erreur-champ" role="alert">{m}</span>
					{/each}
				</div>

				<div class="choix">
					<label>
						<input type="checkbox" bind:checked={formulaire.assujettiTva} />
						Assujetti à la TVA
					</label>
					<label>
						<input type="checkbox" bind:checked={formulaire.soumisRetenue} />
						Soumis à retenue
					</label>
				</div>
				<p class="aide">
					Ces deux indicateurs sont seulement enregistrés : ils n’ont aucun effet comptable. La
					déclaration lit l’étiquette fiscale de chaque ligne d’écriture, jamais ce statut.
				</p>
			</fieldset>

			{#if !creation}
				<fieldset class="groupe">
					<legend>Identifiants légaux ({nomPays})</legend>
					<p class="aide">
						Types admis pour le pays du dossier, un seul identifiant par type. Un doublon avec un
						autre tiers du dossier est signalé, jamais bloqué.
					</p>
					{#if typesIdentifiants === null}
						<p class="aide">
							La liste des types d’identifiants du pays n’a pas pu être lue (pack pays) : vous
							pouvez modifier ou retirer les identifiants existants, mais pas en ajouter d’un autre
							type. Rechargez la page.
						</p>
					{/if}
					{#each formulaire.identifiants as ligne, i (i)}
						<div class="ligne-liste">
							<div class="champ">
								<label for={`tf-id-type-${i}`}>Type de l’identifiant {i + 1}</label>
								<select
									id={`tf-id-type-${i}`}
									aria-describedby={decrit(`identifiants:${i}:type`)}
									aria-invalid={messagesDe(`identifiants:${i}:type`).length > 0}
									bind:value={ligne.type}
								>
									{#each typesProposes(typesIdentifiants, ligne.type) as t (t.code)}
										<option value={t.code}>
											{libelleTypeIdentifiant(t.code, typesIdentifiants)}
										</option>
									{/each}
								</select>
								{#each messagesDe(`identifiants:${i}:type`) as m (m)}
									<span id={idErreur(`identifiants:${i}:type`)} class="erreur-champ" role="alert">
										{m}
									</span>
								{/each}
							</div>
							<div class="champ">
								<label for={`tf-id-valeur-${i}`}>Valeur de l’identifiant {i + 1}</label>
								<input
									id={`tf-id-valeur-${i}`}
									type="text"
									autocomplete="off"
									maxlength={BORNES.valeurIdentifiant}
									aria-describedby={decrit(`identifiants:${i}:valeur`)}
									aria-invalid={messagesDe(`identifiants:${i}:valeur`).length > 0}
									bind:value={ligne.valeur}
								/>
								{#each messagesDe(`identifiants:${i}:valeur`) as m (m)}
									<span id={idErreur(`identifiants:${i}:valeur`)} class="erreur-champ" role="alert">
										{m}
									</span>
								{/each}
							</div>
							<button
								type="button"
								class="bouton bouton-secondaire"
								onclick={() => formulaire.identifiants.splice(i, 1)}
							>
								Retirer l’identifiant {i + 1}
							</button>
						</div>
					{/each}
					<button
						type="button"
						class="bouton bouton-secondaire"
						disabled={typesLibres.length === 0}
						onclick={ajouterIdentifiant}
					>
						Ajouter un identifiant
					</button>
				</fieldset>

				<fieldset class="groupe">
					<legend>Adresses</legend>
					{#each formulaire.adresses as a, i (i)}
						<fieldset class="groupe">
							<legend>Adresse {i + 1}</legend>
							{#each messagesDe(`adresses:${i}`) as m (m)}
								<span id={idErreur(`adresses:${i}`)} class="erreur-champ" role="alert">{m}</span>
							{/each}
							{#each [['libelle', 'Libellé (siège, livraison…)', BORNES.libelle], ['rue', 'Rue', BORNES.rue], ['codePostal', 'Code postal', BORNES.codePostal], ['ville', 'Ville', BORNES.ville], ['region', 'Région', BORNES.ville]] as [cle, nomChamp, max] (cle)}
								<div class="champ">
									<label for={`tf-adr-${cle}-${i}`}>{nomChamp}</label>
									<input
										id={`tf-adr-${cle}-${i}`}
										type="text"
										autocomplete="off"
										maxlength={Number(max)}
										aria-describedby={decrit(`adresses:${i}:${cle}`)}
										aria-invalid={messagesDe(`adresses:${i}:${cle}`).length > 0}
										bind:value={a[cle as 'libelle' | 'rue' | 'codePostal' | 'ville' | 'region']}
									/>
									{#each messagesDe(`adresses:${i}:${cle}`) as m (m)}
										<span id={idErreur(`adresses:${i}:${cle}`)} class="erreur-champ" role="alert">
											{m}
										</span>
									{/each}
								</div>
							{/each}
							<div class="champ">
								<label for={`tf-adr-pays-${i}`}>Pays (code à deux lettres)</label>
								<input
									id={`tf-adr-pays-${i}`}
									type="text"
									autocomplete="off"
									maxlength="2"
									aria-describedby={decrit(`adresses:${i}:pays`)}
									aria-invalid={messagesDe(`adresses:${i}:pays`).length > 0}
									bind:value={a.pays}
								/>
								{#each messagesDe(`adresses:${i}:pays`) as m (m)}
									<span id={idErreur(`adresses:${i}:pays`)} class="erreur-champ" role="alert">
										{m}
									</span>
								{/each}
							</div>
							<button
								type="button"
								class="bouton bouton-secondaire"
								onclick={() => formulaire.adresses.splice(i, 1)}
							>
								Supprimer l’adresse {i + 1}
							</button>
						</fieldset>
					{/each}
					{#each messagesDe('adresses') as m (m)}
						<span id={idErreur('adresses')} class="erreur-champ" role="alert">{m}</span>
					{/each}
					<button
						type="button"
						class="bouton bouton-secondaire"
						disabled={formulaire.adresses.length >= BORNES.adresses}
						onclick={() => formulaire.adresses.push(adresseVide())}
					>
						Ajouter une adresse
					</button>
				</fieldset>

				<fieldset class="groupe">
					<legend>Moyens de contact</legend>
					{#each formulaire.contacts as c, i (i)}
						<div class="ligne-liste">
							<div class="champ">
								<label for={`tf-ct-type-${i}`}>Type du contact {i + 1}</label>
								<select id={`tf-ct-type-${i}`} bind:value={c.type}>
									{#each TYPES_CONTACT as t (t)}
										<option value={t}>{libelleTypeContact(t)}</option>
									{/each}
								</select>
							</div>
							<div class="champ">
								<label for={`tf-ct-valeur-${i}`}>Valeur du contact {i + 1}</label>
								<input
									id={`tf-ct-valeur-${i}`}
									type="text"
									autocomplete="off"
									maxlength={BORNES.valeurContact}
									aria-describedby={decrit(`contacts:${i}:valeur`)}
									aria-invalid={messagesDe(`contacts:${i}:valeur`).length > 0}
									bind:value={c.valeur}
								/>
								{#each messagesDe(`contacts:${i}:valeur`) as m (m)}
									<span id={idErreur(`contacts:${i}:valeur`)} class="erreur-champ" role="alert">
										{m}
									</span>
								{/each}
							</div>
							<div class="champ">
								<label for={`tf-ct-nom-${i}`}>Nom de la personne (facultatif)</label>
								<input
									id={`tf-ct-nom-${i}`}
									type="text"
									autocomplete="off"
									maxlength={BORNES.nom}
									aria-describedby={decrit(`contacts:${i}:nom`)}
									aria-invalid={messagesDe(`contacts:${i}:nom`).length > 0}
									bind:value={c.nom}
								/>
								{#each messagesDe(`contacts:${i}:nom`) as m (m)}
									<span id={idErreur(`contacts:${i}:nom`)} class="erreur-champ" role="alert">
										{m}
									</span>
								{/each}
							</div>
							<button
								type="button"
								class="bouton bouton-secondaire"
								onclick={() => formulaire.contacts.splice(i, 1)}
							>
								Supprimer le contact {i + 1}
							</button>
						</div>
					{/each}
					{#each messagesDe('contacts') as m (m)}
						<span id={idErreur('contacts')} class="erreur-champ" role="alert">{m}</span>
					{/each}
					<button
						type="button"
						class="bouton bouton-secondaire"
						disabled={formulaire.contacts.length >= BORNES.contacts}
						onclick={() => formulaire.contacts.push(contactVide())}
					>
						Ajouter un moyen de contact
					</button>
				</fieldset>
			{/if}
		</fieldset>

		{#if peutModifier}
			<div class="barre-actions">
				<button type="submit" class="bouton" disabled={enCours}>
					{enCours ? 'Enregistrement…' : creation ? 'Créer le tiers' : 'Enregistrer la fiche'}
				</button>
			</div>
		{:else}
			<p class="aide">Votre rôle ne permet pas de modifier cette fiche.</p>
		{/if}
	</form>
</section>

<style>
	.erreur-champ {
		color: var(--couleur-erreur);
		font-size: var(--taille-petite);
	}

	fieldset.sans-cadre {
		border: 0;
		margin: 0;
		padding: 0;
		min-width: 0;
	}

	.ligne-liste {
		display: flex;
		flex-wrap: wrap;
		align-items: flex-end;
		gap: var(--espace-2) var(--espace-4);
		margin-bottom: var(--espace-3);
	}

	.ligne-liste .champ {
		margin-bottom: 0;
	}
</style>
